use berth_core::{blueprint, rules::filter::RuleEvent, tracker::TrackerProject, watcher::Source};
use berth_hub::{
    client::HubClient, serve_with, AdminChange, FactoryWatch, MachineRegistration, Options,
    WorkDone,
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::time::Duration;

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

async fn delivery(forge: &str, host: &str, project: &str, personal_hub: bool) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("hub.db");
    let bind = "127.0.0.1:0".parse().unwrap();
    let options = Options {
        personal_hub,
        ..Default::default()
    };
    let mut hub = serve_with(&db, bind, options.clone()).await.unwrap();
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
    let mut source =
        blueprint::read(include_str!("fixtures/first-path.blueprint.json"), None).unwrap();
    source
        .blueprint
        .events
        .push(serde_json::from_value(json!({"on":"mr.merged","to":"closed"})).unwrap());
    let mut runner = blueprint::Runner::new("app");
    runner.session = Some(blueprint::SessionMode::Single);
    runner.binding = Some(blueprint::Binding {
        workspace: "default".into(),
        tracker: "org/app".into(),
        forge: "org/app".into(),
    });
    for rule in source.compile(&runner).unwrap() {
        client.publish_rule(&json!(rule)).await.unwrap();
    }
    take(&client, 1).await;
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
            agent: Some("agent-1".into()),
            ..WorkDone::default()
        })
        .await
        .unwrap();
    let run = client
        .work_item(KEY)
        .await
        .unwrap()
        .log
        .into_iter()
        .find(|e| e.kind == "run_started")
        .unwrap()
        .run
        .unwrap();
    let created: String = Connection::open(&db)
        .unwrap()
        .query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
            r.get(0)
        })
        .unwrap();
    let project = TrackerProject::parse(project).unwrap();
    let open = FactoryWatch {
        workspace: "default",
        project: &project,
        number: 42,
        key: KEY,
        target: "main",
        created_at: &created,
        merged_at: None,
    };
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
    let hub = serve_with(&db, bind, options).await.unwrap();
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
