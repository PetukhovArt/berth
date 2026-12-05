use berth_core::rules::{parse_rule, to_yaml, Rule};
use berth_hub::client::HubClient;
use berth_hub::{
    serve, serve_with, AdminChange, AuditAction, AuthConfig, Options, OrgChange, StoreChange,
    StoreMirror, EVENT_TAG, HUB_PROTOCOL, KIND_ANSWER, KIND_REQUEST, PROTOCOL_HEADER,
};
use std::collections::BTreeMap;
use std::time::Duration;

const FIXER: &str = "v: 1\nname: fixer\nscope: personal\nharness: claude\n";
const OTHER: &str = "v: 1\nname: other\nscope: personal\nharness: claude\n";

fn require_git() {
    let found = std::process::Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|out| out.status.success());
    assert!(
        found,
        "the Hub Store tests run the real `git`, and none is on PATH: install git 2.38 or newer"
    );
}

async fn start(dir: &tempfile::TempDir) -> String {
    let hub = serve(
        &dir.path().join("hub.db"),
        "127.0.0.1:0".parse().unwrap(),
        Some("admin-secret".into()),
        None,
    )
    .await
    .unwrap();
    format!("http://{}", hub.addr)
}

async fn person(url: &str, name: &str, role: &str) -> (String, String) {
    let (id, token) = HubClient::pair(url, name).await.unwrap();
    HubClient::new(url, "admin-secret")
        .unwrap()
        .admin_change(&AdminChange::SetRole {
            member: id.clone(),
            role: role.into(),
        })
        .await
        .unwrap();
    (id, token)
}

async fn member(url: &str, name: &str) -> (String, HubClient) {
    let (id, token) = person(url, name, "member").await;
    (id, HubClient::new(url, &token).unwrap())
}

fn save(path: &str, content: &str) -> Vec<StoreChange> {
    vec![StoreChange {
        path: path.into(),
        content: Some(content.into()),
    }]
}

async fn git_clone(dir: &std::path::Path, remote: &str, into: &std::path::Path) {
    let empty = dir.join("empty.gitconfig");
    std::fs::write(&empty, "").unwrap();
    let out = tokio::process::Command::new("git")
        .args(["-c", "credential.helper=", "clone", "--quiet", remote])
        .arg(into)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", &empty)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_ASKPASS")
        .env_remove("SSH_ASKPASS")
        .output()
        .await
        .unwrap();
    assert!(
        out.status.success(),
        "git clone failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[tokio::test]
async fn a_member_clones_the_store_and_a_guest_or_a_stranger_cannot() {
    require_git();
    let dir = tempfile::tempdir().unwrap();
    let url = start(&dir).await;
    let (mia_id, mia_token) = person(&url, "mia", "member").await;
    let remote = format!(
        "{}/store/org.git",
        url.replacen("http://", &format!("http://mia:{mia_token}@"), 1)
    );

    git_clone(dir.path(), &remote, &dir.path().join("empty")).await;
    assert!(dir.path().join("empty").join(".git").is_dir());

    let own = format!("members/{mia_id}/definitions/fixer.yaml");
    HubClient::new(&url, &mia_token)
        .unwrap()
        .store_commit(&save(&own, FIXER), None)
        .await
        .unwrap();
    let clone = dir.path().join("clone");
    git_clone(dir.path(), &remote, &clone).await;
    assert_eq!(std::fs::read_to_string(clone.join(&own)).unwrap(), FIXER);

    let refs = format!("{url}/store/org.git/info/refs?service=git-upload-pack");
    let http = reqwest::Client::new();
    let stranger = http.get(&refs).send().await.unwrap();
    assert_eq!(stranger.status(), reqwest::StatusCode::UNAUTHORIZED);
    assert!(stranger
        .headers()
        .get("www-authenticate")
        .is_some_and(|v| v.to_str().unwrap().starts_with("Basic")));

    let (_, gus_token) = person(&url, "gus", "guest").await;
    let guest = http
        .get(&refs)
        .basic_auth("gus", Some(&gus_token))
        .send()
        .await
        .unwrap();
    assert_eq!(guest.status(), reqwest::StatusCode::FORBIDDEN);
    let refused = guest.text().await.unwrap();
    assert!(refused.contains("`store.read`"), "{refused}");

    let push = http
        .get(format!(
            "{url}/store/org.git/info/refs?service=git-receive-pack"
        ))
        .basic_auth("mia", Some(&mia_token))
        .send()
        .await
        .unwrap();
    assert_eq!(push.status(), reqwest::StatusCode::OK);

    let unchecked = http
        .post(format!("{url}/store/org.git/git-receive-pack"))
        .basic_auth("mia", Some(&mia_token))
        .header("content-type", "application/x-git-receive-pack-request")
        .body(Vec::<u8>::new())
        .send()
        .await
        .unwrap();
    assert_eq!(
        unchecked.status(),
        reqwest::StatusCode::SERVICE_UNAVAILABLE,
        "a hub that is not the `berth` program cannot run the push check, so it takes no push"
    );
}

#[tokio::test]
async fn a_member_writes_their_own_folder_and_is_refused_a_team_folder() {
    require_git();
    let dir = tempfile::tempdir().unwrap();
    let url = start(&dir).await;
    let (mia_id, mia) = member(&url, "mia").await;

    let refused = mia
        .store_commit(
            &save("workspaces/w-1/definitions/fixer.yaml", "v: 1\n"),
            None,
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("(403)") && refused.contains("`store.team`"),
        "{refused}"
    );

    let own = format!("members/{mia_id}/definitions/fixer.yaml");
    let landed = mia.store_commit(&save(&own, FIXER), None).await.unwrap();
    let file = mia.store_file(&own).await.unwrap();
    assert_eq!(file.content, FIXER);
    assert_eq!(file.commit, landed.commit);

    let committed: Vec<_> = HubClient::new(&url, "admin-secret")
        .unwrap()
        .admin_view()
        .await
        .unwrap()
        .audit
        .into_iter()
        .filter(|e| e.action == AuditAction::StoreCommitted)
        .collect();
    assert_eq!(committed.len(), 1);
    assert_eq!(committed[0].actor, mia_id);
}

#[tokio::test]
async fn an_invalid_definition_is_refused_on_commit_with_its_line_and_reason() {
    require_git();
    let dir = tempfile::tempdir().unwrap();
    let url = start(&dir).await;
    let (mia_id, mia) = member(&url, "mia").await;
    let own = format!("members/{mia_id}/definitions/fixer.yaml");

    let bad_harness = FIXER.replace("harness: claude", "harness: clod");
    let refused = mia
        .store_commit(&save(&own, &bad_harness), None)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("(400)") && refused.contains("4:") && refused.contains("`clod`"),
        "{refused}"
    );

    let team_scope = FIXER.replace("scope: personal", "scope: org");
    let refused = mia
        .store_commit(&save(&own, &team_scope), None)
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("scope `org`"), "{refused}");

    assert!(mia.store_file(&own).await.is_err());
}

const BOARD: &str =
    "v: 1\nname: board\ntitle: Board\nscope: org\nbridge: 1\npermissions: [channels.read]\n";
const BOARD_HTML: &str = "<!doctype html><p>board</p>\n";

async fn custom_role(url: &str, name: &str, permissions: &[&str]) -> String {
    HubClient::new(url, "admin-secret")
        .unwrap()
        .admin_change(&AdminChange::SaveRole {
            id: None,
            name: name.into(),
            permissions: permissions.iter().map(|p| (*p).to_string()).collect(),
        })
        .await
        .unwrap()
        .roles
        .into_iter()
        .find(|r| r.name == name)
        .unwrap()
        .id
}

#[tokio::test]
async fn an_app_lands_in_org_apps_only_within_its_publishers_permissions() {
    require_git();
    let dir = tempfile::tempdir().unwrap();
    let url = start(&dir).await;
    let (_, ada_token) = person(&url, "ada", "admin").await;
    let ada = HubClient::new(&url, &ada_token).unwrap();
    let app = vec![
        StoreChange {
            path: "org/apps/board/app.yaml".into(),
            content: Some(BOARD.into()),
        },
        StoreChange {
            path: "org/apps/board/index.html".into(),
            content: Some(BOARD_HTML.into()),
        },
    ];
    ada.store_commit(&app, None).await.unwrap();
    assert_eq!(
        ada.store_file("org/apps/board/app.yaml")
            .await
            .unwrap()
            .content,
        BOARD
    );

    let reviewer = custom_role(
        &url,
        "Reviewer",
        &["store.read", "store.write", "store.team"],
    )
    .await;
    let (rex_id, rex_token) = person(&url, "rex", "member").await;
    HubClient::new(&url, "admin-secret")
        .unwrap()
        .admin_change(&AdminChange::SetRole {
            member: rex_id,
            role: reviewer,
        })
        .await
        .unwrap();
    let rex = HubClient::new(&url, &rex_token).unwrap();
    let refused = rex.store_commit(&app, None).await.unwrap_err().to_string();
    assert!(
        refused.contains("(403)") && refused.contains("`channels.read`"),
        "{refused}"
    );

    let html_only = save("org/apps/board/index.html", "<p>changed</p>\n");
    let refused = rex
        .store_commit(&html_only, None)
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("`channels.read`"), "{refused}");
    assert_eq!(
        ada.store_file("org/apps/board/index.html")
            .await
            .unwrap()
            .content,
        BOARD_HTML
    );

    let stray = save("org/apps/board/style.css", "p {}\n");
    let refused = ada
        .store_commit(&stray, None)
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("not a file of an App"), "{refused}");
}

fn store_refs(dir: &std::path::Path) -> String {
    let out = std::process::Command::new("git")
        .args(["for-each-ref", "--format=%(refname)"])
        .env("GIT_DIR", dir.join("hub.store").join("org.git"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

async fn answer(hub: &HubClient, channel: &str, request: i64, verdict: &str) {
    let tags = [vec![EVENT_TAG.to_string(), request.to_string()]];
    hub.publish(channel, KIND_ANSWER, verdict, &tags, None)
        .await
        .unwrap();
}

async fn until_branch_gone(dir: &std::path::Path, branch: &str) {
    let full = format!("refs/heads/{branch}");
    for _ in 0..100 {
        if !store_refs(dir).lines().any(|r| r == full) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("`{branch}` was still in the Hub Store 10 s after its owner answered");
}

async fn audit_actions(url: &str) -> Vec<(AuditAction, String)> {
    HubClient::new(url, "admin-secret")
        .unwrap()
        .admin_view()
        .await
        .unwrap()
        .audit
        .into_iter()
        .map(|e| (e.action, e.actor))
        .collect()
}

#[tokio::test]
async fn an_agents_change_waits_on_its_branch_until_its_owner_approves_it() {
    require_git();
    let dir = tempfile::tempdir().unwrap();
    let url = start(&dir).await;
    let (mia_id, mia) = member(&url, "mia").await;
    let agent = mia.agent("agent-1").await.unwrap();
    let own = format!("members/{mia_id}/definitions/fixer.yaml");

    let proposed = mia
        .store_commit_as(&save(&own, FIXER), None, Some(&agent))
        .await
        .unwrap();
    let request = proposed
        .approval
        .clone()
        .expect("an Agent's change waits for its owner");
    assert!(
        proposed
            .branch
            .starts_with(&format!("proposals/{agent}/fixer-")),
        "{}",
        proposed.branch
    );
    assert!(
        mia.store_file(&own).await.is_err(),
        "the change reached main before approval"
    );
    let branch = format!("refs/heads/{}", proposed.branch);
    assert!(store_refs(dir.path()).lines().any(|r| r == branch));
    let asked = mia
        .read(&request.channel, request.seq - 1, None)
        .await
        .unwrap()
        .into_iter()
        .find(|e| e.seq == request.seq)
        .expect("the request is in the channel");
    assert_eq!(asked.kind, KIND_REQUEST);
    assert_eq!(asked.author, agent);
    assert!(
        asked
            .tags
            .iter()
            .any(|t| t.len() == 2 && t[0] == "detail" && t[1].contains("+ harness: claude")),
        "{:?}",
        asked.tags
    );

    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(
        mia.store_file(&own).await.is_err(),
        "the change reached main unanswered"
    );

    answer(&mia, &request.channel, request.seq, "Approve").await;
    until_branch_gone(dir.path(), &proposed.branch).await;
    assert_eq!(mia.store_file(&own).await.unwrap().content, FIXER);
    let mut approved = false;
    for _ in 0..50 {
        let rows = audit_actions(&url).await;
        assert!(
            rows.contains(&(AuditAction::StoreProposed, mia_id.clone())),
            "{rows:?}"
        );
        if rows.contains(&(AuditAction::StoreApproved, mia_id.clone())) {
            approved = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(approved, "the merge left no `store.approved` audit row");

    let other = format!("members/{mia_id}/definitions/other.yaml");
    let rejected = mia
        .store_commit_as(&save(&other, OTHER), None, Some(&agent))
        .await
        .unwrap();
    let request = rejected
        .approval
        .clone()
        .expect("an Agent's change waits for its owner");
    answer(&mia, &request.channel, request.seq, "Reject").await;
    until_branch_gone(dir.path(), &rejected.branch).await;
    assert!(
        mia.store_file(&other).await.is_err(),
        "a rejected change reached main"
    );
    assert_eq!(mia.store_file(&own).await.unwrap().content, FIXER);
}

fn mention_rule(name: &str, scope: &str, text: &str) -> serde_json::Value {
    let yaml = format!(
        "v: 1
name: {name}
scope: {scope}
trigger: {{ on: hub.mention }}
reaction:
  steps:
    - send_prompt: {{ to: {{ agent: a }}, text: {text} }}
"
    );
    serde_json::to_value(parse_rule(&yaml).unwrap()).unwrap()
}

fn store_git(dir: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .env("GIT_DIR", dir.join("hub.store").join("org.git"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn main_commits(dir: &std::path::Path) -> usize {
    store_git(dir, &["rev-list", "--count", "refs/heads/main"])
        .trim()
        .parse()
        .unwrap_or(0)
}

async fn until_commits(dir: &std::path::Path, count: usize) {
    for _ in 0..100 {
        if main_commits(dir) >= count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!(
        "`main` of the Hub Store had {} commits 10 s after the rule changed, not {count}",
        main_commits(dir)
    );
}

fn rules_on_main(dir: &std::path::Path) -> BTreeMap<String, String> {
    store_git(dir, &["ls-tree", "-r", "--name-only", "refs/heads/main"])
        .lines()
        .filter(|path| path.contains("/rules/"))
        .map(|path| {
            let spec = format!("refs/heads/main:{path}");
            (path.to_string(), store_git(dir, &["show", spec.as_str()]))
        })
        .collect()
}

async fn live_workspace_rules(hub: &HubClient) -> BTreeMap<String, String> {
    hub.rules()
        .await
        .unwrap()
        .into_iter()
        .filter_map(|view| {
            let workspace = view.scope.strip_prefix("workspace:")?.to_string();
            let rule: Rule = serde_json::from_value(view.ast).unwrap();
            Some((
                format!("workspaces/{workspace}/rules/{}.yaml", view.id),
                to_yaml(&rule),
            ))
        })
        .collect()
}

#[tokio::test]
async fn publishing_changing_and_deleting_a_workspace_rule_mirrors_each_into_the_store() {
    require_git();
    let dir = tempfile::tempdir().unwrap();
    let url = start(&dir).await;
    let (eve_id, eve_token) = person(&url, "eve", "admin").await;
    let eve = HubClient::new(&url, &eve_token).unwrap();
    let shop = eve
        .org_change(&OrgChange::SaveWorkspace {
            id: None,
            name: "shop".into(),
            slug: "shop".into(),
        })
        .await
        .unwrap()
        .workspaces
        .into_iter()
        .find(|w| w.slug == "shop")
        .unwrap()
        .id;
    let team = format!("workspace:{shop}");
    eve.publish_rule(&mention_rule("mine", "personal", "go"))
        .await
        .unwrap();

    let published = eve
        .publish_rule(&mention_rule("team", &team, "go"))
        .await
        .unwrap()
        .rule;
    until_commits(dir.path(), 1).await;
    let mirrored = rules_on_main(dir.path());
    assert_eq!(mirrored.len(), 1, "{mirrored:?}");
    assert_eq!(mirrored, live_workspace_rules(&eve).await);
    let made = store_git(
        dir.path(),
        &["log", "-1", "--format=%ae%n%cn%n%s", "refs/heads/main"],
    );
    let made: Vec<&str> = made.lines().collect();
    assert_eq!(made[0], format!("{eve_id}@hub.berth"));
    assert_eq!(made[1], "berth hub");
    assert!(
        made[2].contains("`team`") && made[2].contains(&published.version[..12]),
        "{made:?}"
    );

    eve.publish_rule(&mention_rule("team", &team, "go again"))
        .await
        .unwrap();
    until_commits(dir.path(), 2).await;
    let changed = rules_on_main(dir.path());
    assert_ne!(changed, mirrored);
    assert_eq!(changed, live_workspace_rules(&eve).await);

    eve.delete_rule(&published.id).await.unwrap();
    until_commits(dir.path(), 3).await;
    assert!(rules_on_main(dir.path()).is_empty());
    assert!(live_workspace_rules(&eve).await.is_empty());

    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(main_commits(dir.path()), 3);
    assert!(
        !audit_actions(&url).await.iter().any(|(action, _)| matches!(
            action,
            AuditAction::StoreCommitted | AuditAction::StorePushed
        ))
    );
}

fn forge_git(forge: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .env("GIT_DIR", forge)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "someone")
        .env("GIT_AUTHOR_EMAIL", "someone@forge.example")
        .env("GIT_COMMITTER_NAME", "someone")
        .env("GIT_COMMITTER_EMAIL", "someone@forge.example")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} on the forge failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

async fn mirror_view(url: &str, token: &str) -> Option<StoreMirror> {
    let view: serde_json::Value = reqwest::Client::new()
        .get(format!("{url}/store"))
        .bearer_auth(token)
        .header(PROTOCOL_HEADER, HUB_PROTOCOL.to_string())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    serde_json::from_value(view["mirror"].clone()).unwrap()
}

async fn until_mirror(url: &str, token: &str, done: impl Fn(&StoreMirror) -> bool) -> StoreMirror {
    let mut last = None;
    for _ in 0..150 {
        last = mirror_view(url, token).await;
        if last.as_ref().is_some_and(&done) {
            return last.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the mirror state did not settle in 15 s: {last:?}");
}

#[tokio::test]
async fn the_store_main_reaches_the_forge_mirror_and_a_forge_main_moved_on_its_own_is_kept() {
    require_git();
    let dir = tempfile::tempdir().unwrap();
    let forge = dir.path().join("forge.git");
    let init = std::process::Command::new("git")
        .args(["init", "--quiet", "--bare", "--initial-branch=main"])
        .arg(&forge)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    let config = format!(
        "[store]\nmirror = \"{}\"\n",
        forge.display().to_string().replace('\\', "/")
    );
    let hub = serve_with(
        &dir.path().join("hub.db"),
        "127.0.0.1:0".parse().unwrap(),
        Options {
            admin_token: Some("admin-secret".into()),
            auth: Some(AuthConfig::parse(&config, dir.path()).unwrap()),
            ..Options::default()
        },
    )
    .await
    .unwrap();
    let url = format!("http://{}", hub.addr);
    let (ada_id, ada_token) = person(&url, "ada", "admin").await;
    let ada = HubClient::new(&url, &ada_token).unwrap();
    let own = format!("members/{ada_id}/definitions/fixer.yaml");

    let first = ada
        .store_commit(&save(&own, FIXER), None)
        .await
        .unwrap()
        .commit;
    let pushed = until_mirror(&url, &ada_token, |m| {
        m.pushed.as_deref() == Some(first.as_str())
    })
    .await;
    assert_eq!(forge_git(&forge, &["rev-parse", "refs/heads/main"]), first);
    assert_eq!(pushed.error, None);
    assert!(pushed.pushed_at_ms.is_some());

    let tree = format!("{first}^{{tree}}");
    let stray = forge_git(
        &forge,
        &[
            "commit-tree",
            tree.as_str(),
            "-p",
            first.as_str(),
            "-m",
            "edited on the forge",
        ],
    );
    forge_git(&forge, &["update-ref", "refs/heads/main", stray.as_str()]);
    let other = format!("members/{ada_id}/definitions/other.yaml");
    ada.store_commit(&save(&other, OTHER), None).await.unwrap();
    let refused = until_mirror(&url, &ada_token, |m| m.error.is_some()).await;
    assert_eq!(
        forge_git(&forge, &["rev-parse", "refs/heads/main"]),
        stray,
        "the hub never overwrites the forge's `main`"
    );
    assert_eq!(refused.pushed.as_deref(), Some(first.as_str()));
    let error = refused.error.unwrap();
    assert!(error.contains("one way"), "{error}");

    let (_, mia_token) = person(&url, "mia", "member").await;
    assert_eq!(
        mirror_view(&url, &mia_token).await,
        None,
        "only an admin sees the mirror"
    );
}
