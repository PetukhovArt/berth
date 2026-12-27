//! The one owner of the daemon's stateful measurements.
//!
//! CPU is a delta between two sweeps and the token tally is a byte offset
//! into a file, so both only mean anything in sequence. `GetMetrics` is
//! handled per client connection in a detached task, so measuring on
//! request would date every delta from whichever client swept last — and
//! multiply the transcript I/O by however many clients happen to be
//! attached. A measurement whose correctness depends on that is not a
//! measurement.
//!
//! So this loop measures, and [`Daemon::last_sample`] is what a request
//! reads. Both hazards close structurally rather than by locking:
//! [`CpuTimes`] and [`UsageTailer`] are locals of this loop, so there is no
//! sharing to get wrong, and the loop is the only writer of the published
//! sample, so ordering is its own program order.
//!
//! Each tick also reads the names the CLIs hold for their conversations
//! (`crate::cli_title`), and the transcript pass reports Claude's `/rename`
//! lines, so this loop applies them to the agent and terminal rows as well.

use crate::cli_title;
use crate::context_fill::{self, ContextReader};
use crate::metrics::CpuTimes;
use crate::registry::Daemon;
pub(crate) use crate::usage::transcript_of;
use crate::usage::{AgentTranscript, Sweep, UsageTailer};
use berth_core::{env, AgentId, ContextFill, SessionRef, TerminalId, TokenUsage};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// How often the process table is swept. A CPU delta wants a regular,
/// not-too-long interval.
const TICK: Duration = Duration::from_secs(5);

/// Transcripts are re-read every Nth tick. A token total is monotone and
/// nobody notices 15s of staleness, while a CPU delta is meaningless if
/// irregular — so the two cadences differ inside one loop rather than
/// across two, which would let the card's two columns disagree about which
/// sessions exist.
const TOKENS_EVERY: u32 = 3;

pub async fn run(daemon: Arc<Daemon>) {
    tokio::join!(sample(daemon.clone()), capture_usage(daemon));
}

async fn capture_usage(daemon: Arc<Daemon>) {
    let mut interval = tokio::time::interval(TICK);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut after = String::new();
    loop {
        tokio::select! {
            _ = daemon.shutdown.cancelled() => break,
            _ = interval.tick() => {}
        }
        let worker = daemon.clone();
        after = match tokio::task::spawn_blocking(move || crate::usage::capture(&worker, &after))
            .await
        {
            Ok(Ok(next)) => next,
            _ => {
                tracing::warn!("usage capture deferred");
                String::new()
            }
        };
    }
}

async fn sample(daemon: Arc<Daemon>) {
    let mut interval = crate::env_interval(env::METRICS_SAMPLE_MS, TICK.as_millis() as u64);
    let mut cpu: Option<CpuTimes> = None;
    let mut tailer = UsageTailer::default();
    let mut context_reader = ContextReader::default();
    let mut title_cache = cli_title::TitleCache::default();
    // The token sweep runs on its own slower cadence, so the ticks between
    // two of them re-publish the last tally rather than dropping the
    // column to "not measured" and back.
    let mut last_tokens: HashMap<AgentId, TokenUsage> = HashMap::new();
    let mut last_context: HashMap<AgentId, ContextFill> = HashMap::new();
    let mut tick: u32 = 0;
    let mut host = crate::metrics::HostSampler::new();
    loop {
        tokio::select! {
            _ = daemon.shutdown.cancelled() => break,
            _ = interval.tick() => {}
        }
        host.sample();
        // Nobody is looking, so this would be pure new work. A client that
        // attaches waits one tick for its first CPU reading, which it was
        // going to do anyway — the first sweep has nothing to subtract.
        if daemon.events.receiver_count() == 0 {
            cpu = None;
            if tick.is_multiple_of(TOKENS_EVERY) {
                tailer = sweep_leased(&daemon, tailer).await;
            }
            tick = tick.wrapping_add(1);
            continue;
        }

        let pids = daemon.session_pids();
        // `sweep` takes the live agents as its whole truth and forgets the
        // cursors of everyone absent, so it must not be called on a tick
        // that has no list to give it: an empty slice reads as "every
        // session ended" and throws away every byte offset, which would
        // re-read each transcript from zero on the next real sweep.
        let transcripts = tick
            .is_multiple_of(TOKENS_EVERY)
            .then(|| transcript_inputs(&daemon, &pids));
        let context_sources = tick
            .is_multiple_of(TOKENS_EVERY)
            .then(|| context_fill::terminal_sources(&daemon, &pids));
        tick = tick.wrapping_add(1);

        // One blocking hop for both: `ps` and the transcript reads are
        // filesystem work, and keeping them in one task keeps the row set
        // coherent inside the published snapshot.
        let live: Vec<SessionRef> = pids.iter().map(|(sref, _, _)| sref.clone()).collect();
        let probes = cli_title::probes(&daemon, &live);
        let terminals: Vec<(TerminalId, u32)> = pids
            .iter()
            .filter_map(|(sref, pid, _)| match sref {
                SessionRef::Terminal(id) => Some((id.clone(), *pid)),
                SessionRef::Agent(_) => None,
            })
            .collect();
        let prev = cpu.take();
        let mut lent = std::mem::take(&mut tailer);
        let mut lent_cache = std::mem::take(&mut title_cache);
        let mut lent_reader = std::mem::take(&mut context_reader);
        let handle = tokio::task::spawn_blocking(move || {
            let table = berth_core::platform::process_table();
            let (snapshot, next) = crate::metrics::collect(&table, pids, prev.as_ref());
            let tokens = transcripts.map(|t| lent.sweep(&t));
            let context = context_sources.map(|s| lent_reader.sweep(&s));
            let names = cli_title::titles(&probes, &mut lent_cache);
            let claude_dir = cli_title::claude_sessions_dir();
            let terminal_names = cli_title::terminal_titles(&table, &terminals, &claude_dir);
            let terminal_sessions = cli_title::terminal_sessions(&table, &terminals, &claude_dir);
            (
                snapshot,
                next,
                (lent, lent_cache, lent_reader),
                (tokens, context),
                (names, terminal_names, terminal_sessions),
            )
        });
        let (
            mut snapshot,
            next,
            (returned, returned_cache, returned_reader),
            (swept, context),
            (names, terminal_names, terminal_sessions),
        ) = match handle.await {
            Ok(done) => done,
            Err(err) => {
                // The tailer went into the task and died with it, so the
                // next sweep starts every cursor over and re-reads each
                // transcript whole. Correct, but expensive and otherwise
                // invisible.
                tracing::warn!(error = %err, "metrics sample failed; token cursors reset");
                continue;
            }
        };
        cpu = Some(next);
        tailer = returned;
        title_cache = returned_cache;
        context_reader = returned_reader;
        // A `/rename` typed in the CLI is a name a human chose, so it
        // replaces the row's name the way `r` in berth does — once per new
        // name, so a later berth rename is not undone on the next tick.
        // The two Claude sources can disagree for a moment, and alternating
        // between them would rename the row back and forth; the file wins.
        let transcript_names = swept
            .as_ref()
            .map(|s| s.titles.as_slice())
            .unwrap_or_default()
            .iter()
            .filter(|(id, _)| !names.iter().any(|(named, _, _)| named == id))
            .map(|(id, title)| (id, title.as_str(), crate::agent::TitleKind::User));
        for (id, title, kind) in names
            .iter()
            .map(|(id, title, kind)| (id, title.as_str(), *kind))
            .chain(transcript_names)
        {
            if let Err(e) = daemon.apply_cli_title(id, title, kind) {
                tracing::warn!(agent = %id, error = %e, "adopting /rename title failed");
            }
        }
        for (id, title) in &terminal_names {
            if let Err(e) = daemon.adopt_terminal_cli_title(id, title) {
                tracing::warn!(terminal = %id, error = %e, "adopting /rename title failed");
            }
        }
        for (id, session_id) in &terminal_sessions {
            if let Err(e) = daemon.record_terminal_session(id, session_id) {
                tracing::warn!(terminal = %id, error = %e, "recording the terminal's conversation failed");
            }
        }
        if let Some(swept) = swept {
            persist(&daemon, &swept);
            last_tokens = live_tokens(swept);
        }
        if let Some(context) = context {
            last_context = context;
        }
        for session in &mut snapshot.sessions {
            if let SessionRef::Agent(id) = &session.session {
                session.tokens = last_tokens.get(id).cloned();
                session.context = last_context.get(id).copied();
            }
        }
        daemon.publish_sample(snapshot);
    }
}

fn live_tokens(mut swept: Sweep) -> HashMap<AgentId, TokenUsage> {
    swept
        .tokens
        .retain(|agent, _| !swept.incomplete.contains(agent));
    swept.tokens
}

fn persist(daemon: &Daemon, swept: &Sweep) {
    if let Err(e) = crate::usage_store::record(&daemon.store, swept) {
        tracing::warn!(error = %format!("{e:#}"), "saving token usage failed");
    }
}

async fn sweep_leased(daemon: &Arc<Daemon>, mut tailer: UsageTailer) -> UsageTailer {
    let leased: Vec<AgentTranscript> = transcript_inputs(daemon, &daemon.session_pids())
        .into_iter()
        .filter(|t| crate::model_access::is_leased(&daemon.store, &t.agent))
        .collect();
    if leased.is_empty() {
        return tailer;
    }
    let swept = tokio::task::spawn_blocking(move || {
        let swept = tailer.sweep(&leased);
        (tailer, swept)
    })
    .await;
    match swept {
        Ok((returned, swept)) => {
            persist(daemon, &swept);
            returned
        }
        Err(err) => {
            tracing::warn!(error = %err, "unattended token sweep failed; token cursors reset");
            UsageTailer::default()
        }
    }
}

fn chat_inputs(daemon: &Daemon) -> Vec<AgentTranscript> {
    daemon
        .acp
        .live_sessions()
        .into_iter()
        .filter_map(|(id, session_id)| {
            Some(AgentTranscript {
                session_id: Some(session_id),
                hinted: None,
                ..transcript_of(daemon, &id)?
            })
        })
        .collect()
}

fn transcript_inputs(
    daemon: &Daemon,
    pids: &[(SessionRef, u32, Option<berth_core::PrewarmInfo>)],
) -> Vec<AgentTranscript> {
    // Point lookups per live agent, not `load_tree`: this runs on a timer
    // forever, and a handful of running sessions should not cost a scan of
    // every project, worktree and terminal the install ever had.
    let chat = chat_inputs(daemon);
    let mut inputs: Vec<AgentTranscript> = pids
        .iter()
        .filter_map(|(sref, _, _)| match sref {
            SessionRef::Agent(id) if !daemon.acp.is_live(id) => Some(id),
            SessionRef::Agent(_) | SessionRef::Terminal(_) => None,
        })
        .filter_map(|id| transcript_of(daemon, id))
        .collect();
    inputs.extend(chat);
    inputs
}

#[test]
fn live_tokens_exclude_incomplete_measurements_without_losing_stored_counts() {
    use crate::registry::tests::{seed_agent, seed_projects, seed_worktree, test_daemon};
    use berth_core::AgentKind;
    let daemon = test_daemon();
    seed_projects(&daemon, &["p"]);
    seed_worktree(&daemon, "p", "w", "/tmp/p", true);
    seed_agent(&daemon, "a1", "w", Some("session"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("projects/p/session.jsonl");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let row =
        r#"{"type":"assistant","message":{"id":"a","model":"m","usage":{"input_tokens":17}}}"#;
    std::fs::write(&path, format!("{row}\n")).unwrap();
    let input = AgentTranscript {
        agent: AgentId("a1".into()),
        kind: AgentKind::Claude,
        home: dir.path().to_owned(),
        profile: None,
        cwd: dir.path().to_owned(),
        session_id: Some("session".into()),
        hinted: Some(path),
    };
    let swept = UsageTailer::default().sweep(&[input]);
    persist(&daemon, &swept);
    let saved = crate::usage_store::read(&daemon.store, None).unwrap();
    assert_eq!(saved[0].tokens.by_model[0].input, 17);
    assert!(live_tokens(swept).is_empty());
}
