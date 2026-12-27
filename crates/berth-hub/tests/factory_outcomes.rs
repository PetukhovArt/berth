use berth_core::{blueprint, rules::filter::RuleEvent, tracker::TrackerProject, watcher::Source};
use berth_hub::{
    client::HubClient, serve_with, AdminChange, FactoryWatch, Hub, MachineRegistration, Options,
    WorkDone,
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::time::Duration;

mod deliveries;

const KEY: &str = "org/app#4";
const MACHINE: &str = "mc-annbox00001";

async fn take(client: &HubClient, n: i64) {
    client
        .rule_inbound(&RuleEvent {
            id: format!("intake-{n}"),
            source: Source::new("tracker", ""),
            at_ms: n,
            kind: "tracker.issue_taken".into(),
            payload: json!({"workspace":"default","issue":{"key":KEY}}),
        })
        .await
        .unwrap();
}

async fn item(client: &HubClient) -> Value {
    json!(client.factory().await.unwrap().items[0])
}

#[tokio::test]
async fn only_the_embedded_watch_can_confirm_the_current_delivery() {
    delivery("github", "github.com", "github:org/app", true).await;
    delivery(
        "gitlab",
        "lab.example.org",
        "gitlab:lab.example.org/org/app",
        true,
    )
    .await;
    delivery("github", "github.com", "github:org/app", false).await;
}

async fn setup(db: &std::path::Path, host: &str, personal_hub: bool) -> (Hub, HubClient, String) {
    let bind = "127.0.0.1:0".parse().unwrap();
    let options = Options {
        personal_hub,
        ..Default::default()
    };
    let hub = serve_with(db, bind, options).await.unwrap();
    let url = format!("http://{}", hub.addr);
    let (member, token) = HubClient::pair(&url, "ann").await.unwrap();
    let admin = HubClient::new(&url, &hub.admin_token).unwrap();
    admin
        .admin_change(&AdminChange::SetRole {
            member,
            role: "admin".into(),
        })
        .await
        .unwrap();
    let client = HubClient::new(&url, &token).unwrap();
    client
        .resolve_projects(&[format!("git@{host}:org/app.git")])
        .await
        .unwrap();
    client
        .register_machine(&MachineRegistration {
            id: MACHINE.into(),
            name: "ann-box".into(),
            labels: vec!["os:linux".into(), "isolation:host".into()],
            facts: json!({"capacity":{"max":4,"running":0}}),
            accepts: vec!["own".into()],
        })
        .await
        .unwrap();
    (hub, client, token)
}

async fn install(client: &HubClient, start_stage: bool, base: Option<&str>) {
    let mut source =
        blueprint::read(include_str!("fixtures/first-path.blueprint.json"), None).unwrap();
    if start_stage {
        source.blueprint.events[0].to = None;
        source.blueprint.events[0].stage = Some("triage".into());
    }
    source
        .blueprint
        .events
        .push(serde_json::from_value(json!({"on":"mr.merged","to":"closed"})).unwrap());
    let mut runner = blueprint::Runner::new("app");
    runner.team_review = base.is_some();
    runner.to = base.map(str::to_owned);
    runner.session = Some(blueprint::SessionMode::Single);
    runner.binding = Some(blueprint::Binding {
        workspace: "default".into(),
        tracker: "org/app".into(),
        forge: "org/app".into(),
    });
    for rule in source.compile(&runner).unwrap() {
        client.publish_rule(&json!(rule)).await.unwrap();
    }
}

async fn place(client: &HubClient, n: i64) -> String {
    take(client, n).await;
    let work = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(work) = client.machine_work(MACHINE).await.unwrap().pop() {
                break work;
            }
        }
    })
    .await
    .unwrap();
    client
        .machine_work_done(&WorkDone {
            id: work.id,
            agent: Some(format!("agent-{n}")),
            ..WorkDone::default()
        })
        .await
        .unwrap();
    client
        .work_item(KEY)
        .await
        .unwrap()
        .log
        .into_iter()
        .rev()
        .find(|e| e.kind == "run_started")
        .unwrap()
        .run
        .unwrap()
}

fn now(db: &std::path::Path) -> String {
    Connection::open(db)
        .unwrap()
        .query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
            r.get(0)
        })
        .unwrap()
}

async fn delivery(forge: &str, host: &str, project: &str, personal_hub: bool) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("hub.db");
    let (mut hub, client, token) = setup(&db, host, personal_hub).await;
    let url = format!("http://{}", hub.addr);
    let admin = HubClient::new(&url, &hub.admin_token).unwrap();
    install(&client, false, None).await;
    let run = place(&client, 1).await;
    let created = now(&db);
    let project = TrackerProject::parse(project).unwrap();
    let open = open_request(&project, &created);
    let merged = FactoryWatch {
        merged_at: Some(&created),
        ..open
    };
    let observe = |watch| hub.observe_factory_mr(&token, watch).unwrap();
    assert!(!observe(merged));
    assert!(!observe(FactoryWatch {
        workspace: "other",
        ..open
    }));
    let other = TrackerProject::parse("gitlab:example.com/org/app").unwrap();
    assert!(!observe(FactoryWatch {
        project: &other,
        ..open
    }));
    let insecure = TrackerProject::parse("gitlab:http://lab.example.org/org/app").unwrap();
    assert!(!observe(FactoryWatch {
        project: &insecure,
        ..open
    }));
    assert!(!observe(FactoryWatch {
        created_at: "2001-01-01T00:00:00Z",
        ..open
    }));
    assert!(!hub.observe_factory_mr("forged", open).unwrap());
    let (member, other_token) = HubClient::pair(&url, "bob").await.unwrap();
    admin
        .admin_change(&AdminChange::SetRole {
            member,
            role: "admin".into(),
        })
        .await
        .unwrap();
    assert!(!hub.observe_factory_mr(&other_token, open).unwrap());
    assert_eq!(observe(open), personal_hub);
    assert!(!observe(open));
    assert!(!observe(FactoryWatch {
        number: 43,
        ..merged
    }));
    assert!(!observe(FactoryWatch {
        target: "other",
        ..merged
    }));
    client.rule_inbound(&RuleEvent {
        id: format!("forge:{forge}/org/app/42:merge_request_merged"),
        source: Source::new("forge", ""),
        at_ms: 2,
        kind: "forge.merge_request_merged".into(),
        payload: json!({"work_item":KEY,"merge_request":{"connector":forge,"number":42,"project":"org/app"},
            "source_branch":format!("factory/{KEY}"),"target_branch":"main"}),
    }).await.unwrap();
    let closed = item(&client).await;
    assert_eq!(closed["state"], "closed");
    assert!(closed["merged"].is_null());
    if !personal_hub {
        assert!(!observe(merged));
        hub.task.abort();
        return;
    }
    assert!(observe(merged));
    assert!(!observe(merged));
    let confirmed = item(&client).await;
    assert_eq!(confirmed["merged"]["run"], run);
    assert_eq!(confirmed["merged"]["number"], 42);
    assert_eq!(confirmed["owner_answers"], 0);
    let bob = HubClient::new(&url, &other_token).unwrap();
    assert!(item(&bob).await["merged"].is_null());
    assert!(bob
        .work_item(KEY)
        .await
        .unwrap()
        .log
        .iter()
        .all(|l| !l.kind.starts_with("forge_")));
    hub.task.abort();
    let _ = (&mut hub.task).await;
    let options = Options {
        personal_hub,
        ..Default::default()
    };
    let hub = serve_with(&db, "127.0.0.1:0".parse().unwrap(), options)
        .await
        .unwrap();
    let client = HubClient::new(&format!("http://{}", hub.addr), &token).unwrap();
    assert_eq!(item(&client).await["merged"], confirmed["merged"]);
    let copy = Connection::open(dir.path().join("hub.factory.db")).unwrap();
    let count: i64 = copy.query_row(
        "SELECT COUNT(*) FROM factory_merges WHERE key=?1 AND run=?2 AND forge=?3 AND number=42",
        [KEY, &run, forge], |row| row.get(0),
    ).unwrap();
    assert_eq!(count, 1);
    drop(copy);
    let observe = |watch| hub.observe_factory_mr(&token, watch).unwrap();
    assert!(observe(FactoryWatch { number: 43, ..open }));
    assert!(item(&client).await["merged"].is_null());
    take(&client, 3).await;
    assert!(!observe(merged));
    assert!(item(&client).await["merged"].is_null());
    hub.task.abort();
}

fn open_request<'a>(project: &'a TrackerProject, created: &'a str) -> FactoryWatch<'a> {
    FactoryWatch {
        workspace: "default",
        project,
        number: 42,
        key: KEY,
        target: "main",
        default_branch: Some("main"),
        created_at: created,
        merged_at: None,
    }
}

#[tokio::test]
async fn only_requests_created_between_placement_and_closure_belong_to_the_run() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("hub.db");
    let (hub, client, token) = setup(&db, "github.com", true).await;
    install(&client, false, None).await;
    let run = place(&client, 1).await;
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch(
        "UPDATE machine_work SET created_at=unixepoch('2026-01-01')*1000;
         UPDATE audit SET at=unixepoch('2026-01-02')*1000+500 WHERE action='agent.placed';
         INSERT INTO work_item_log (key,n,at,kind,from_state,to_state,detail)
         SELECT key,max(n)+1,unixepoch('2026-01-03')*1000,'moved','running','closed','{}'
         FROM work_item_log GROUP BY key;",
    )
    .unwrap();
    let project = TrackerProject::parse("github:org/app").unwrap();
    let observe = |watch| hub.observe_factory_mr(&token, watch).unwrap();
    for created in [
        "2026-01-01T12:00:00Z",
        "2026-01-02T00:00:00.499Z",
        "2026-01-03T00:00:00.001Z",
    ] {
        assert!(!observe(open_request(&project, created)), "{created}");
    }
    let open = open_request(&project, "2026-01-02T00:00:00Z");
    assert!(observe(open));
    assert!(observe(FactoryWatch {
        merged_at: Some("2026-01-03T12:00:00Z"),
        ..open
    }));
    assert_eq!(item(&client).await["merged"]["run"], run);
    hub.task.abort();
}

#[tokio::test]
async fn target_must_match_the_project_default_or_the_explicit_base() {
    for base in [None, Some("release")] {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("hub.db");
        let (hub, client, token) = setup(&db, "github.com", true).await;
        install(&client, false, base).await;
        place(&client, 1).await;
        let project = TrackerProject::parse("github:org/app").unwrap();
        let created = now(&db);
        let open = open_request(&project, &created);
        let observe = |watch| hub.observe_factory_mr(&token, watch).unwrap();
        assert!(!observe(FactoryWatch {
            target: "scratch",
            ..open
        }));
        if base.is_some() {
            assert!(!observe(open));
        } else {
            assert!(!observe(FactoryWatch {
                default_branch: None,
                ..open
            }));
        }
        let allowed = FactoryWatch {
            target: base.unwrap_or("trunk"),
            default_branch: Some("trunk"),
            ..open
        };
        assert!(observe(allowed));
        if base.is_none() {
            assert!(!observe(FactoryWatch {
                default_branch: Some("changed"),
                merged_at: Some(&created),
                ..allowed
            }));
        }
        assert!(observe(FactoryWatch {
            merged_at: Some(&created),
            ..allowed
        }));
        assert_eq!(item(&client).await["merged"]["number"], 42);
        hub.task.abort();
    }
}

#[tokio::test]
async fn a_new_intake_replaces_the_merge_even_without_a_closed_transition() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("hub.db");
    let (hub, client, token) = setup(&db, "github.com", true).await;
    install(&client, true, None).await;
    let project = TrackerProject::parse("github:org/app").unwrap();
    for n in 1..=2 {
        let run = place(&client, n).await;
        assert_eq!(item(&client).await["state"], "new");
        assert!(item(&client).await["merged"].is_null());
        let created = now(&db);
        let open = FactoryWatch {
            number: n as u64,
            ..open_request(&project, &created)
        };
        let merged = FactoryWatch {
            merged_at: Some(&created),
            ..open
        };
        assert!(!hub.observe_factory_mr(&token, merged).unwrap());
        assert!(hub.observe_factory_mr(&token, open).unwrap());
        assert!(hub.observe_factory_mr(&token, merged).unwrap());
        assert_eq!(item(&client).await["merged"]["run"], run);
    }
    hub.task.abort();
}

#[tokio::test]
async fn disabling_a_rule_blocks_new_evidence_but_preserves_confirmed_history() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("hub.db");
    let (hub, client, token) = setup(&db, "github.com", true).await;
    install(&client, false, None).await;
    let run = place(&client, 1).await;
    let project = TrackerProject::parse("github:org/app").unwrap();
    let created = now(&db);
    let open = open_request(&project, &created);
    let merged = FactoryWatch {
        merged_at: Some(&created),
        ..open
    };
    let rule: String = Connection::open(&db)
        .unwrap()
        .query_row("SELECT rule FROM rule_runs WHERE id=?1", [&run], |r| {
            r.get(0)
        })
        .unwrap();
    client.set_rule_status(&rule, false).await.unwrap();
    assert!(!hub.observe_factory_mr(&token, open).unwrap());
    client.set_rule_status(&rule, true).await.unwrap();
    assert!(hub.observe_factory_mr(&token, open).unwrap());
    client.set_rule_status(&rule, false).await.unwrap();
    assert!(!hub.observe_factory_mr(&token, merged).unwrap());
    client.set_rule_status(&rule, true).await.unwrap();
    assert!(hub.observe_factory_mr(&token, merged).unwrap());
    client.set_rule_status(&rule, false).await.unwrap();
    assert_eq!(item(&client).await["merged"]["run"], run);
    let conn = Connection::open(&db).unwrap();
    assert_eq!(conn.execute(
        "UPDATE work_item_log SET detail=json_remove(detail,'$.verified') WHERE kind='forge_opened' AND run=?1",
        [&run],
    ).unwrap(), 1);
    assert!(item(&client).await["merged"].is_null());
    hub.task.abort();
}

#[tokio::test]
async fn abandoned_or_stopped_runs_cannot_acquire_a_merge() {
    for stop in [
        "UPDATE rule_runs SET status='abandoned' WHERE id=?1",
        "INSERT INTO work_item_log (key,n,at,kind,run,detail)
         SELECT key,max(n)+1,max(at),'run_stopped',?1,'{}' FROM work_item_log GROUP BY key",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("hub.db");
        let (hub, client, token) = setup(&db, "github.com", true).await;
        install(&client, false, None).await;
        let run = place(&client, 1).await;
        let project = TrackerProject::parse("github:org/app").unwrap();
        let created = now(&db);
        let open = open_request(&project, &created);
        assert!(hub.observe_factory_mr(&token, open).unwrap());
        assert_eq!(
            Connection::open(&db)
                .unwrap()
                .execute(stop, [&run])
                .unwrap(),
            1
        );
        let merged = FactoryWatch {
            merged_at: Some(&created),
            ..open
        };
        assert!(!hub.observe_factory_mr(&token, merged).unwrap(), "{stop}");
        assert!(item(&client).await["merged"].is_null());
        hub.task.abort();
    }
}
