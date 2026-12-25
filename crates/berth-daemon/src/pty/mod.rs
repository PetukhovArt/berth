pub mod capture;
#[cfg(windows)]
mod host_job;
pub mod kill;
pub mod kitty;
mod own_dir;
pub mod progress;
pub mod ring;
pub mod suggestion;
pub mod title;

use anyhow::{Context, Result};
use berth_core::SessionRef;
use capture::{Capture, CaptureExt};
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use progress::ProgressScanner;
use ring::ScrollbackRing;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use title::TitleScanner;
use tokio::sync::{broadcast, mpsc};

const RING_CAPACITY: usize = 1024 * 1024;
/// Flush coalesced output at this size…
const COALESCE_BYTES: usize = 8 * 1024;
/// …or this long after the first pending byte, whichever comes first. A hard
/// deadline (not a quiet-gap timer): a child streaming continuously in small
/// chunks must still flush on time, or output arrives in laggy 8KB lumps.
const COALESCE_HOLD: std::time::Duration = std::time::Duration::from_millis(5);
/// Reader thread → pump channel bound; blocking_send gives natural
/// backpressure against a fire-hosing child.
const READER_CHANNEL_BOUND: usize = 64;
/// After the polite SIGHUP, how long the child gets to exit before its whole
/// process group is SIGKILLed.
const KILL_GRACE: std::time::Duration = std::time::Duration::from_secs(3);
/// Windows only: how long the child waiter holds its `Eof` after the child
/// exits, so the ConPTY host's final output beats it through the channel
/// (there is no EOF race to lose on Unix — see `spawn_reader_thread`).
#[cfg(windows)]
const EXIT_DRAIN: std::time::Duration = std::time::Duration::from_millis(100);
/// Size a session is spawned at when no client is attached to say better
/// (prewarms, respawns after a move, restarts). The first attach resizes it
/// to the real pane, so these only shape the child's first paint.
pub const DEFAULT_COLS: u16 = 80;
pub const DEFAULT_ROWS: u16 = 24;
/// The two bytes every output scanner in this module keys on: ESC opens a
/// CSI/OSC sequence, BEL is the classic OSC terminator.
pub(crate) const ESC: u8 = 0x1b;
pub(crate) const BEL: u8 = 0x07;

/// A `PtySize` in cells only. Nothing here knows pixel dimensions, and
/// leaving them zero is what every caller wants.
fn pty_size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    }
}

pub fn kill_console_hosts_before_exit() {
    #[cfg(windows)]
    host_job::kill_every_host();
}

#[cfg(windows)]
pub fn harden_dll_search() {
    use std::sync::Once;
    use windows_sys::Win32::System::LibraryLoader::{
        SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_APPLICATION_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let flags = LOAD_LIBRARY_SEARCH_APPLICATION_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
        if unsafe { SetDefaultDllDirectories(flags) } == 0 {
            tracing::warn!(
                error = %std::io::Error::last_os_error(),
                "SetDefaultDllDirectories failed — bare LoadLibrary calls may search PATH"
            );
        }
    });
}

/// Broadcast to attached clients (and, later, the status machine).
#[derive(Clone, Debug)]
pub enum PtyEvent {
    Output {
        seq: u64,
        data: Vec<u8>,
    },
    Exited {
        exit_code: Option<i32>,
    },
    /// The child's OSC 9;4 progress state flipped. For agent CLIs this is a
    /// busy/idle edge the status machine trusts — notably it is the *only*
    /// end-of-turn signal after the user cancels, which fires no hook.
    Progress {
        busy: bool,
    },
    /// The child's window title flipped between its working glyph and its
    /// idle one. Claude Code 2.1.270 emits no OSC 9;4, so this is the only
    /// end-of-turn news left there — but the title also reads idle while a
    /// permission prompt waits, so only a turn already believed to be
    /// running may act on it. See `pty::title`.
    TitleIdle {
        idle: bool,
    },
    Suggestion,
}

enum ReaderMsg {
    Data(Vec<u8>),
    Eof { exit_code: Option<i32> },
}

pub struct PtySession {
    pub sref: SessionRef,
    writer: Mutex<Box<dyn Write + Send>>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    /// Child pid: drives the SIGHUP → SIGKILL escalation (the child is its
    /// PTY session's leader — portable-pty does setsid — so pgid == pid)
    /// and the metrics panel's process-tree sums.
    pub child_pid: Option<u32>,
    pub ring: Mutex<ScrollbackRing>,
    pub events: broadcast::Sender<PtyEvent>,
    /// Last applied size, for the attach-time SIGWINCH jiggle.
    last_size: Mutex<(u16, u16)>,
    /// Kitty keyboard negotiation state, fed by the pump from live output.
    kitty: Mutex<kitty::KittyScanner>,
    /// ConPTY's `INHERIT_CURSOR` handshake blocks the child until its
    /// `ESC[6n` is answered; the pump answers from here (see `core::dsr`).
    #[cfg(windows)]
    dsr: Mutex<berth_core::dsr::DsrScanner>,
    /// OSC 9;4 busy/idle tracking, likewise fed from live output.
    progress: Mutex<ProgressScanner>,
    /// OSC 0/2 title-glyph tracking: the same news for a CLI that has
    /// stopped advertising OSC 9;4.
    title: Mutex<TitleScanner>,
    suggestion: Mutex<Option<suggestion::SuggestionScanner>>,
    /// The child's process tree, claimed at spawn: what the kill watchdog
    /// reaches for when the child outlives its hangup (see `pty::kill`).
    group: kill::ProcessGroup,
    /// Raw-output capture, off unless `BERTH_PTY_CAPTURE` is set.
    capture: Mutex<Option<Capture>>,
}

pub struct SpawnSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: std::path::PathBuf,
    /// Extra env vars (BERTH_* for agents). Plain terminals get none.
    pub env: Vec<(String, String)>,
    /// Env var names to scrub from the inherited environment.
    pub scrub_env: Vec<&'static str>,
    pub cols: u16,
    pub rows: u16,
}

impl PtySession {
    /// Spawn the child in a fresh PTY and start its reader thread + pump task.
    pub fn spawn(sref: SessionRef, spec: SpawnSpec) -> Result<Arc<Self>> {
        #[cfg(windows)]
        harden_dll_search();
        let pty_system = native_pty_system();
        #[cfg(windows)]
        let hosts_before = host_job::hosts_before_openpty();
        let pair = pty_system
            .openpty(pty_size(spec.cols, spec.rows))
            .context("openpty")?;

        let mut cmd = CommandBuilder::new(&spec.program);
        cmd.args(&spec.args);
        cmd.cwd(&spec.cwd);
        // The child paints berth's grid, not the terminal the daemon was
        // started from: name that grid and drop the colour overrides the
        // daemon inherited. Unix agent launches restate all three after the
        // login shell's profile too (`login_shell_wrap`).
        cmd.env("TERM", berth_core::env::PANE_TERM);
        cmd.env("COLORTERM", berth_core::env::PANE_COLORTERM);
        for name in berth_core::env::PANE_COLOR_OVERRIDES
            .iter()
            .chain(berth_core::env::HOST_AGENT_SESSION_VARS)
        {
            cmd.env_remove(name);
        }
        for name in spec.scrub_env {
            cmd.env_remove(name);
        }
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }
        if let Some(path) = own_dir::path() {
            cmd.env("PATH", path);
        }

        let child = pair
            .slave
            .spawn_command(cmd)
            .context("spawn child in pty")?;
        drop(pair.slave);

        let killer = child.clone_killer();
        let child_pid = child.process_id();
        // Claimed here, at the earliest moment the child exists, because the
        // group is what reaches its grandchildren later (see `pty::kill`).
        let group = kill::ProcessGroup::claim(child_pid);
        let reader = pair.master.try_clone_reader().context("clone pty reader")?;
        let writer = pair.master.take_writer().context("take pty writer")?;

        let (events, _) = broadcast::channel(256);
        let mut capture = Capture::open(&sref);
        capture.resize(spec.cols, spec.rows);
        let session = Arc::new(Self {
            sref,
            writer: Mutex::new(writer),
            master: Mutex::new(pair.master),
            killer: Mutex::new(killer),
            child_pid,
            group,
            ring: Mutex::new(ScrollbackRing::new(RING_CAPACITY)),
            events,
            last_size: Mutex::new((spec.cols, spec.rows)),
            kitty: Mutex::new(kitty::KittyScanner::new()),
            #[cfg(windows)]
            dsr: Mutex::new(berth_core::dsr::DsrScanner::new()),
            progress: Mutex::new(ProgressScanner::new()),
            title: Mutex::new(TitleScanner::new()),
            suggestion: Mutex::new(None),
            capture: Mutex::new(capture),
        });

        let (tx, rx) = mpsc::channel::<ReaderMsg>(READER_CHANNEL_BOUND);
        spawn_reader_thread(reader, child, tx);
        tokio::spawn(pump(session.clone(), rx));
        #[cfg(windows)]
        host_job::tie_new_hosts_to_this_process(hosts_before);
        Ok(session)
    }

    pub fn write_input(&self, data: &[u8]) -> Result<()> {
        self.write_reply(data)
    }

    /// Write bytes the *daemon* owes the child (kitty/DA1/DSR replies) —
    /// same pipe as `write_input`, but not user input
    fn write_reply(&self, data: &[u8]) -> Result<()> {
        let mut w = self.writer.lock().unwrap();
        w.write_all(data)?;
        w.flush()?;
        Ok(())
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        let master = self.master.lock().unwrap();
        master.resize(pty_size(cols, rows))?;
        *self.last_size.lock().unwrap() = (cols, rows);
        if let Some(scanner) = self.suggestion.lock().unwrap().as_mut() {
            scanner.resize(cols, rows);
        }
        self.capture.lock().unwrap().resize(cols, rows);
        Ok(())
    }

    pub fn size(&self) -> (u16, u16) {
        *self.last_size.lock().unwrap()
    }

    /// Resize on attach. The kernel only delivers SIGWINCH on a *change*, so
    /// when the requested size equals the current one, jiggle (rows-1 then
    /// back) to force a full-screen repaint — the dtach trick.
    pub fn resize_with_jiggle(&self, cols: u16, rows: u16) -> Result<()> {
        let same = { *self.last_size.lock().unwrap() == (cols, rows) };
        if same && rows > 1 {
            let master = self.master.lock().unwrap();
            master.resize(pty_size(cols, rows - 1))?;
            master.resize(pty_size(cols, rows))?;
            Ok(())
        } else {
            self.resize(cols, rows)
        }
    }

    /// Hang the child up politely, then kill its whole process group if it
    /// hasn't exited within [`KILL_GRACE`]. The group kill also reaps
    /// grandchildren that would otherwise hold the slave open (no EOF →
    /// reader thread, pump task, and the 1MB ring all pinned forever).
    pub fn kill(&self) {
        // Subscribe before signalling so an immediate exit can't be missed.
        let mut rx = self.events.subscribe();
        let _ = self.killer.lock().unwrap().kill();
        let Some(pid) = self.child_pid else { return };
        let sref = self.sref.clone();
        // The watchdog carries its own clone of the group, so the group
        // outlives this session being dropped mid-grace.
        let group = self.group.clone();
        // Watchdog on a plain thread: it must not hold the session Arc (that
        // would pin the ring), and it outlives any tokio context `kill` was
        // called from.
        std::thread::Builder::new()
            .name("pty-kill-watchdog".into())
            .stack_size(64 * 1024)
            .spawn(move || {
                let deadline = std::time::Instant::now() + KILL_GRACE;
                while std::time::Instant::now() < deadline {
                    loop {
                        use tokio::sync::broadcast::error::TryRecvError;
                        match rx.try_recv() {
                            Ok(PtyEvent::Exited { .. }) | Err(TryRecvError::Closed) => return,
                            Ok(_) | Err(TryRecvError::Lagged(_)) => continue,
                            Err(TryRecvError::Empty) => break,
                        }
                    }
                    // The leader being gone strictly precedes the Exited
                    // broadcast, so this also covers an Exited lost to lag.
                    if !group.leader_alive() {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                tracing::warn!(session = ?sref, pid, "child ignored the hangup — killing its process group");
                group.kill_all();
            })
            .expect("spawn pty kill watchdog");
    }

    pub(crate) fn role_process_group(&self) -> kill::ProcessGroup {
        self.group.clone()
    }

    pub fn print_notice(&self, text: &str) {
        let data = text.as_bytes().to_vec();
        let seq = self.ring.lock().unwrap().append(&data);
        let _ = self.events.send(PtyEvent::Output { seq, data });
    }

    pub fn snapshot(&self, from_seq: Option<u64>) -> (u64, Vec<u8>) {
        self.ring.lock().unwrap().snapshot_from(from_seq)
    }

    /// The child's advertised OSC 9;4 busy state, or `None` if it never
    /// advertised one (a CLI without a progress bar, or one not started yet).
    pub fn progress_busy(&self) -> Option<bool> {
        self.progress.lock().unwrap().busy()
    }

    /// Whether the child's window title currently reads idle, or `None` if
    /// it never set one. Only meaningful for a turn believed to be running —
    /// see `pty::title`.
    pub fn title_idle(&self) -> Option<bool> {
        self.title.lock().unwrap().idle()
    }

    pub fn arm_suggestion_scan(&self) {
        let (cols, rows) = *self.last_size.lock().unwrap();
        let mut scanner = suggestion::SuggestionScanner::new(cols, rows);
        let (_, replay) = self.snapshot(None);
        scanner.feed(&replay);
        *self.suggestion.lock().unwrap() = Some(scanner);
    }

    pub fn suggested_prompt(&self) -> Option<String> {
        self.suggestion.lock().unwrap().as_ref()?.current()
    }
}

/// PTY reads are blocking → dedicated thread per session.
///
/// Who notices the exit differs by platform. On Unix the child's death
/// closes the slave, the read returns EOF, and the same thread reaps the
/// child for its exit code. On Windows the ConPTY host holds the master
/// pipe open until `ClosePseudoConsole`, so EOF never announces the exit —
/// a separate waiter thread reaps the child and sends `Eof` itself, after
/// [`EXIT_DRAIN`] so the host's final bytes beat it through the channel.
fn spawn_reader_thread(
    mut reader: Box<dyn Read + Send>,
    #[allow(unused_mut)] mut child: Box<dyn portable_pty::Child + Send + Sync>,
    tx: mpsc::Sender<ReaderMsg>,
) {
    #[cfg(windows)]
    let tx_reader = {
        let mut child = child;
        let tx_waiter = tx.clone();
        std::thread::Builder::new()
            .name("pty-child-waiter".into())
            .stack_size(64 * 1024)
            .spawn(move || {
                let exit_code = child.wait().ok().map(|st| st.exit_code() as i32);
                std::thread::sleep(EXIT_DRAIN);
                let _ = tx_waiter.blocking_send(ReaderMsg::Eof { exit_code });
            })
            .expect("spawn pty child waiter thread");
        tx
    };
    #[cfg(unix)]
    let tx_reader = tx;

    std::thread::Builder::new()
        .name("pty-reader".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            let mut buf = [0u8; 16 * 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if tx_reader
                            .blocking_send(ReaderMsg::Data(buf[..n].to_vec()))
                            .is_err()
                        {
                            break;
                        }
                    }
                }
            }
            // Unix: EOF is how the exit announces itself — reap here.
            // Windows: the waiter owns the child and already reported it.
            #[cfg(unix)]
            {
                let exit_code = child.wait().ok().map(|st| st.exit_code() as i32);
                let _ = tx_reader.blocking_send(ReaderMsg::Eof { exit_code });
            }
        })
        .expect("spawn pty reader thread");
}

/// Drains the reader channel: append to the ring (always — detach is free),
/// coalesce bursts, broadcast to whoever is attached.
async fn pump(session: Arc<PtySession>, mut rx: mpsc::Receiver<ReaderMsg>) {
    let mut pending: Vec<u8> = Vec::new();

    let flush = |session: &PtySession, pending: &mut Vec<u8>| {
        if pending.is_empty() {
            return;
        }
        // The ConPTY host's cursor query gates the child's launch, so it is
        // answered first, before anything else looks at the bytes.
        #[cfg(windows)]
        {
            let hits = session.dsr.lock().unwrap().feed(pending);
            for _ in 0..hits {
                if let Err(e) = session.write_reply(berth_core::dsr::DSR_REPLY) {
                    tracing::warn!(error = %e, "DSR reply write failed");
                }
            }
        }
        // Kitty keyboard negotiation rides in the output stream; nothing else
        // would ever answer the child's queries (tmux does the same).
        let reply = session.kitty.lock().unwrap().feed(pending).reply;
        if !reply.is_empty() {
            if let Err(e) = session.write_reply(&reply) {
                tracing::warn!(error = %e, "kitty/DA reply write failed");
            }
        }
        let busy_edge = session.progress.lock().unwrap().feed(pending);
        let title_edge = session.title.lock().unwrap().feed(pending);
        let suggestion_edge = match session.suggestion.lock().unwrap().as_mut() {
            Some(scanner) => scanner.feed(pending).is_some(),
            None => false,
        };
        session.capture.lock().unwrap().output(pending);
        let seq = session.ring.lock().unwrap().append(pending);
        let _ = session.events.send(PtyEvent::Output {
            seq,
            data: std::mem::take(pending),
        });
        if let Some(busy) = busy_edge {
            tracing::debug!(session = ?session.sref, busy, "child progress state changed");
            let _ = session.events.send(PtyEvent::Progress { busy });
        }
        if let Some(idle) = title_edge {
            tracing::debug!(session = ?session.sref, idle, "child title glyph changed");
            let _ = session.events.send(PtyEvent::TitleIdle { idle });
        }
        if suggestion_edge {
            let _ = session.events.send(PtyEvent::Suggestion);
        }
    };

    'outer: loop {
        if pending.is_empty() {
            match rx.recv().await {
                Some(ReaderMsg::Data(d)) => pending.extend_from_slice(&d),
                Some(ReaderMsg::Eof { exit_code }) => {
                    let _ = session.events.send(PtyEvent::Exited { exit_code });
                    break;
                }
                None => break,
            }
        }
        // Coalesce until the deadline or the size cap; the deadline is fixed
        // at the first pending byte so continuous streams still flush on time.
        let deadline = tokio::time::Instant::now() + COALESCE_HOLD;
        while pending.len() < COALESCE_BYTES {
            tokio::select! {
                msg = rx.recv() => match msg {
                    Some(ReaderMsg::Data(d)) => pending.extend_from_slice(&d),
                    Some(ReaderMsg::Eof { exit_code }) => {
                        flush(&session, &mut pending);
                        let _ = session.events.send(PtyEvent::Exited { exit_code });
                        break 'outer;
                    }
                    None => {
                        flush(&session, &mut pending);
                        break 'outer;
                    }
                },
                _ = tokio::time::sleep_until(deadline) => break,
            }
        }
        flush(&session, &mut pending);
    }
    tracing::info!(session = ?session.sref, "pty pump ended");
}

#[cfg(test)]
mod tests {
    use super::*;
    use berth_core::AgentId;

    /// A child that prints `marker` and exits — for asserting on both ends
    /// of a session's life.
    fn print_child(marker: &str) -> (String, Vec<String>) {
        #[cfg(unix)]
        {
            (
                "/bin/sh".into(),
                vec!["-c".into(), format!("printf '{marker}'")],
            )
        }
        #[cfg(windows)]
        {
            (
                "powershell.exe".into(),
                vec![
                    "-NoProfile".into(),
                    "-Command".into(),
                    format!("Write-Host {marker}"),
                ],
            )
        }
    }

    /// The whole life of a PTY SESSION: the child runs, its output lands in
    /// the SCROLLBACK RING, and its exit is broadcast. On Windows each step
    /// has its own machinery to regress — the pump's DSR reply is what lets
    /// the ConPTY child start at all, and the waiter thread is what turns
    /// its exit into `Exited` (the master pipe never EOFs on it).
    #[tokio::test]
    async fn child_output_reaches_the_ring_and_the_exit_is_reported() {
        let (program, args) = print_child("PTY_RING_MARKER");
        let session = PtySession::spawn(
            SessionRef::Agent(AgentId::generate()),
            SpawnSpec {
                program,
                args,
                cwd: std::env::temp_dir(),
                env: vec![],
                scrub_env: Vec::new(),
                cols: DEFAULT_COLS,
                rows: DEFAULT_ROWS,
            },
        )
        .unwrap();
        let mut rx = session.events.subscribe();
        // Generous on purpose: this is a hang guard, not a speed assertion.
        // A cold `powershell.exe` on a GitHub windows runner took longer than
        // 10s to print one line, and locally the whole test is sub-second.
        let exited = tokio::time::timeout(std::time::Duration::from_secs(60), async {
            loop {
                match rx.recv().await {
                    Ok(PtyEvent::Exited { .. }) => break,
                    Ok(_) => continue,
                    Err(e) => panic!("event stream ended without Exited: {e}"),
                }
            }
        })
        .await;
        let (_, replay) = session.snapshot(None);
        let text = String::from_utf8_lossy(&replay);
        assert!(
            exited.is_ok(),
            "no Exited within 60s; ring so far: {text:?}"
        );
        assert!(
            text.contains("PTY_RING_MARKER"),
            "child output never reached the ring: {text:?}"
        );
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn openpty_does_not_sideload_conpty_dll_from_path() {
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

        let (program, args) = print_child("CONPTY_DLL_GUARD");
        let session = PtySession::spawn(
            SessionRef::Agent(AgentId::generate()),
            SpawnSpec {
                program,
                args,
                cwd: std::env::temp_dir(),
                env: vec![],
                scrub_env: Vec::new(),
                cols: DEFAULT_COLS,
                rows: DEFAULT_ROWS,
            },
        )
        .unwrap();
        let mut rx = session.events.subscribe();
        let exited = tokio::time::timeout(std::time::Duration::from_secs(60), async {
            loop {
                match rx.recv().await {
                    Ok(PtyEvent::Exited { .. }) => break,
                    Ok(_) => continue,
                    Err(e) => panic!("event stream ended without Exited: {e}"),
                }
            }
        })
        .await;
        let (_, replay) = session.snapshot(None);
        let text = String::from_utf8_lossy(&replay);
        assert!(
            exited.is_ok(),
            "no Exited within 60s; ring so far: {text:?}"
        );
        assert!(
            text.contains("CONPTY_DLL_GUARD"),
            "child output never reached the ring: {text:?}"
        );

        let beside_exe = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("conpty.dll").is_file()))
            .unwrap_or(false);
        if !beside_exe {
            let name: Vec<u16> = "conpty.dll\0".encode_utf16().collect();
            let loaded = unsafe { GetModuleHandleW(name.as_ptr()) };
            assert!(
                loaded.is_null(),
                "conpty.dll was sideloaded from outside the application directory"
            );
        }
    }

    /// Closing a session must take every process its agent left behind.
    /// Claude Code stops a Bash task by killing only its top shell, so a
    /// `vitest` behind `npx` -> `cmd` lives on with its parent gone: no parent
    /// link leads to it any more, and only the Job Object still holds it.
    #[cfg(windows)]
    #[tokio::test]
    async fn killing_a_session_takes_its_orphaned_grandchildren() {
        use std::time::{Duration, Instant};
        use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

        /// This test's ping, and whether the process that started it still runs.
        fn find_ping(system: &mut System, ip: &str) -> Option<(Pid, bool)> {
            system.refresh_processes_specifics(
                ProcessesToUpdate::All,
                true,
                ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always),
            );
            let (pid, ping) = system.processes().iter().find(|(_, p)| {
                p.name().eq_ignore_ascii_case("ping.exe")
                    && p.cmd().iter().any(|arg| arg.to_str() == Some(ip))
            })?;
            let parent_alive = ping
                .parent()
                .is_some_and(|parent| system.process(parent).is_some());
            Some((*pid, parent_alive))
        }

        // A loopback address of its own tells this test's ping from any other.
        let n = std::process::id();
        let ip = format!(
            "127.{}.{}.{}",
            (n >> 16) & 0xff,
            (n >> 8) & 0xff,
            n % 250 + 1
        );
        // `start /b` hands the ping off and cmd exits, orphaning it.
        let script = format!(
            "Start-Process -WindowStyle Hidden cmd.exe -ArgumentList '/c start /b ping -n 600 {ip}'; Start-Sleep 600"
        );
        let session = PtySession::spawn(
            SessionRef::Agent(AgentId::generate()),
            SpawnSpec {
                program: "powershell.exe".into(),
                args: vec!["-NoProfile".into(), "-Command".into(), script],
                cwd: std::env::temp_dir(),
                env: vec![],
                scrub_env: Vec::new(),
                cols: DEFAULT_COLS,
                rows: DEFAULT_ROWS,
            },
        )
        .unwrap();

        let mut system = System::new();
        // Generous for the same cold-powershell reason as the ring test above.
        let deadline = Instant::now() + Duration::from_secs(60);
        let pid = loop {
            match find_ping(&mut system, &ip) {
                Some((pid, false)) => break pid,
                _ if Instant::now() > deadline => panic!("no orphaned ping within 60s"),
                _ => tokio::time::sleep(Duration::from_millis(200)).await,
            }
        };

        session.kill();
        drop(session);
        let deadline = Instant::now() + Duration::from_secs(15);
        while find_ping(&mut system, &ip).is_some() {
            if Instant::now() > deadline {
                if let Some(ping) = system.process(pid) {
                    ping.kill();
                }
                panic!("the orphaned grandchild outlived its session");
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// The pane is berth's grid, not the terminal the daemon was started
    /// from: every child hears `TERM`/`COLORTERM` for that grid, and a
    /// `NO_COLOR` or `FORCE_COLOR` the daemon inherited never reaches it.
    #[cfg(unix)]
    #[tokio::test]
    async fn child_is_told_the_pane_is_a_truecolor_terminal() {
        // The daemon's own environment is the base the child is built from,
        // so the overrides have to sit there for the scrub to be exercised.
        // Only this test sets them, and only until the spawn has read them.
        let before: Vec<(&str, Option<std::ffi::OsString>)> = ["NO_COLOR", "FORCE_COLOR", "TERM"]
            .into_iter()
            .map(|name| (name, std::env::var_os(name)))
            .collect();
        std::env::set_var("NO_COLOR", "1");
        std::env::set_var("FORCE_COLOR", "0");
        std::env::set_var("TERM", "foot");
        let session = PtySession::spawn(
            SessionRef::Agent(AgentId::generate()),
            SpawnSpec {
                program: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    r#"printf 'env=%s|%s|%s|%s' "$TERM" "$COLORTERM" "${NO_COLOR-unset}" "${FORCE_COLOR-unset}""#
                        .into(),
                ],
                cwd: std::env::temp_dir(),
                env: vec![],
                scrub_env: Vec::new(),
                cols: DEFAULT_COLS,
                rows: DEFAULT_ROWS,
            },
        )
        .unwrap();
        for (name, value) in before {
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
        let mut rx = session.events.subscribe();
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                match rx.recv().await {
                    Ok(PtyEvent::Exited { .. }) => break,
                    Ok(_) => continue,
                    Err(e) => panic!("event stream ended: {e}"),
                }
            }
        })
        .await
        .expect("child exits within 10s");
        let (_, bytes) = session.snapshot(None);
        let out = String::from_utf8_lossy(&bytes);
        assert!(
            out.contains("env=xterm-256color|truecolor|unset|unset"),
            "child saw: {out:?}"
        );
    }
}
