use berth_hub::client::HubClient;
use berth_hub::{
    serve_with_ttl, AdminChange, AuditAction, MachineChange, MachineRegistration, TeamStatus,
    CAPABILITY_MACHINES,
};
use serde_json::json;
use std::time::Duration;

const ADMIN: &str = "admin-secret";

async fn person(url: &str, name: &str, role: &str) -> HubClient {
    let (id, token) = HubClient::pair(url, name).await.unwrap();
    HubClient::new(url, ADMIN)
        .unwrap()
        .admin_change(&AdminChange::SetRole {
            member: id,
            role: role.into(),
        })
        .await
        .unwrap();
    HubClient::new(url, &token).unwrap()
}

fn build_box(accepts: &[&str]) -> MachineRegistration {
    MachineRegistration {
        id: "mc-buildbox0001".into(),
        name: "build-box".into(),
        labels: vec!["os:linux".into(), "gpu".into(), "gpu".into()],
        facts: json!({ "capacity": { "max": 4, "running": 0 } }),
        accepts: accepts.iter().map(|a| a.to_string()).collect(),
    }
}

#[tokio::test]
async fn a_machine_registers_with_its_labels_and_reads_live_until_it_stops_asking() {
    let dir = tempfile::tempdir().unwrap();
    let hub = serve_with_ttl(
        &dir.path().join("hub.db"),
        "127.0.0.1:0".parse().unwrap(),
        Some(ADMIN.into()),
        Duration::from_millis(400),
    )
    .await
    .unwrap();
    let url = format!("http://{}", hub.addr);
    let ann = person(&url, "ann", "member").await;
    let bob = person(&url, "bob", "member").await;
    let guest = person(&url, "gus", "guest").await;
    let boss = person(&url, "boss", "admin").await;
    assert!(ann
        .hub_version()
        .await
        .unwrap()
        .capabilities
        .iter()
        .any(|c| c == CAPABILITY_MACHINES));

    let mine = ann.register_machine(&build_box(&["own"])).await.unwrap();
    assert!(mine.live);
    let detail = mine.detail.unwrap();
    assert_eq!(detail.labels, ["gpu", "os:linux"]);
    assert_eq!(detail.team, TeamStatus::Own);

    let taken = bob
        .register_machine(&build_box(&["own"]))
        .await
        .unwrap_err()
        .to_string();
    assert!(taken.contains("(403)"), "{taken}");
    let refused = guest
        .register_machine(&MachineRegistration {
            id: "mc-guestbox01".into(),
            name: "guest-box".into(),
            ..build_box(&[])
        })
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("`agents.join`"), "{refused}");

    let seen_by_bob = bob.machines().await.unwrap();
    assert_eq!(seen_by_bob.len(), 1);
    assert_eq!(seen_by_bob[0].name, "build-box");
    assert!(seen_by_bob[0].live);
    assert!(seen_by_bob[0].detail.is_none());

    let not_offered = boss
        .machine_change(&MachineChange::SetTeam {
            machine: "build-box".into(),
            team: true,
        })
        .await
        .unwrap_err()
        .to_string();
    assert!(not_offered.contains("(409)"), "{not_offered}");
    ann.register_machine(&build_box(&["own", "team"]))
        .await
        .unwrap();
    boss.machine_change(&MachineChange::SetTeam {
        machine: "build-box".into(),
        team: true,
    })
    .await
    .unwrap();
    let team = bob.machines().await.unwrap();
    assert_eq!(team[0].detail.as_ref().unwrap().team, TeamStatus::Team);

    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(!ann.machines().await.unwrap()[0].live);
    assert!(
        ann.register_machine(&build_box(&["own", "team"]))
            .await
            .unwrap()
            .live
    );

    let removed = bob
        .machine_change(&MachineChange::Remove {
            machine: "build-box".into(),
        })
        .await
        .unwrap_err()
        .to_string();
    assert!(removed.contains("`machines.manage`"), "{removed}");
    assert!(ann
        .machine_change(&MachineChange::Remove {
            machine: "build-box".into(),
        })
        .await
        .unwrap()
        .is_empty());

    let audit = boss.admin_view().await.unwrap().audit;
    for action in [
        AuditAction::MachineRegistered,
        AuditAction::MachineChanged,
        AuditAction::MachineRemoved,
    ] {
        assert!(audit.iter().any(|e| e.action == action), "{action:?}");
    }
}
