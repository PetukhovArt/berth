use std::sync::Arc;
use std::time::Duration;

use berth_core::acp::QueueId;
use berth_core::blueprint;
use berth_core::codec::{read_frame, write_frame};
use berth_core::rules::filter::RuleEvent;
use berth_core::transport::Stream;
use berth_core::watcher::Source;
use berth_core::{
    AgentId, ClientRequest, FeedbackKind, FeedbackRequest, Origin, ServerEvent, PROTOCOL_VERSION,
    SCOPED_CHANNEL_PROTOCOL_VERSION,
};
use berth_hub::client::HubClient;
use berth_hub::{MachineRegistration, WorkDone};
use serde_json::{json, Value};

use super::mock::mock_agent_args;
use super::providers::AcpProvider;
use super::replay::daemon_in;
use super::wire::DaemonHost;
use crate::embedded_hub::KEY as HUB;
use crate::registry::Daemon;

const TICKET: &str = "org/app#1";
const MACHINE: &str = "mc-annbox00001";

async fn connected_pair() -> (Stream, Stream) {
    #[cfg(unix)]
    return Stream::pair().unwrap();
    #[cfg(windows)]
    {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let near = Stream::connect(listener.local_addr().unwrap());
        let (near, far) = tokio::join!(near, listener.accept());
        (near.unwrap(), far.unwrap().0)
    }
}

struct Client(Stream);

impl Client {
    async fn connect(daemon: &Arc<Daemon>, protocol_version: u32, origin: Option<Origin>) -> Self {
        let (near, far) = connected_pair().await;
        tokio::spawn(crate::server::handle_client(daemon.clone(), far));
        let mut client = Client(near);
        client.send(ClientRequest::Hello { protocol_version }).await;
        let hello = read_frame::<ServerEvent, _>(&mut client.0).await.unwrap();
        assert!(matches!(hello, Some(ServerEvent::HelloOk { .. })));
        if let Some(origin) = origin {
            client.send(ClientRequest::DeclareOrigin { origin }).await;
        }
        client
    }

    async fn send(&mut self, request: ClientRequest) {
        write_frame(&mut self.0, &request).await.unwrap();
    }

    async fn ask(&mut self, request: ClientRequest) {
        self.send(request).await;
        loop {
            match read_frame::<ServerEvent, _>(&mut self.0).await.unwrap() {
                Some(ServerEvent::Ack { req_id: 1, .. }) => return,
                Some(ServerEvent::Error { message, .. }) => panic!("{message}"),
                Some(_) => {}
                None => panic!("the daemon hung up"),
            }
        }
    }

    async fn prompt(&mut self, agent: &AgentId, text: &str) {
        self.ask(ClientRequest::AcpPrompt {
            req_id: 1,
            agent: agent.clone(),
            text: text.into(),
            attachments: Vec::new(),
        })
        .await;
    }
}

struct Ticket {
    _dir: tempfile::TempDir,
    _served: berth_hub::Hub,
    hub: HubClient,
    daemon: Arc<Daemon>,
    agent: AgentId,
    work: String,
}

async fn place(hub: &HubClient) -> String {
    let source = include_str!("../../../berth-hub/tests/fixtures/first-path.blueprint.json");
    let mut runner = blueprint::Runner::new("app");
    runner.session = Some(blueprint::SessionMode::Single);
    runner.binding = Some(blueprint::Binding {
        workspace: "default".into(),
        tracker: "org/app".into(),
        forge: "org/app".into(),
    });
    hub.resolve_projects(&["git@github.com:org/app.git".into()])
        .await
        .unwrap();
    hub.register_machine(&MachineRegistration {
        id: MACHINE.into(),
        name: "ann-box".into(),
        labels: vec!["os:linux".into(), "isolation:host".into()],
        facts: json!({"capacity":{"max":4,"running":0}}),
        accepts: vec!["own".into()],
    })
    .await
    .unwrap();
    for rule in blueprint::read(source, None)
        .unwrap()
        .compile(&runner)
        .unwrap()
    {
        hub.publish_rule(&json!(rule)).await.unwrap();
    }
    hub.rule_inbound(&RuleEvent {
        id: "intake".into(),
        source: Source::new("tracker", ""),
        at_ms: 1,
        kind: "tracker.issue_taken".into(),
        payload: json!({"workspace":"default","issue":{"key":TICKET},"work_item":TICKET}),
    })
    .await
    .unwrap();
    for _ in 0..100 {
        if let Some(work) = hub.machine_work(MACHINE).await.unwrap().pop() {
            return work.id;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the ticket was not placed");
}

impl Ticket {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (_served, hub) = crate::hub_rules::tests::test_hub(dir.path(), "embedded").await;
        let work = place(&hub).await;
        let (daemon, worktree, _) = daemon_in(dir.path()).await.unwrap();
        let script = dir.path().join("agent.json");
        let steps = json!([
            {"expect": "initialize", "result": {"protocolVersion": 1, "agentCapabilities": {}}},
            {"expect": "session/new", "result": {"sessionId": "mock-1"}},
            {"expect": "never"}
        ]);
        std::fs::write(&script, steps.to_string()).unwrap();
        let provider = AcpProvider {
            id: "mock".into(),
            name: "Mock".into(),
            command: std::env::current_exe().unwrap().display().to_string(),
            args: mock_agent_args(&script),
            driver: berth_core::acp::ACP_DRIVER.into(),
            enabled: true,
        };
        let agent = AgentId::generate();
        let host = Arc::new(DaemonHost {
            agent: agent.clone(),
        });
        daemon
            .create_acp_agent_with(
                agent.clone(),
                worktree,
                "lead".into(),
                provider,
                false,
                None,
                None,
                host,
            )
            .unwrap();
        let launch = crate::role_run::RoleLaunch {
            hub_key: HUB.into(),
            work: work.clone(),
            run: serde_json::from_value(json!({"role":"lead","task":TICKET})).unwrap(),
            brief: None,
        };
        crate::role_run::remember(&daemon.store, &agent, &launch).unwrap();
        Ticket {
            _dir: dir,
            _served,
            hub,
            daemon,
            agent,
            work,
        }
    }

    async fn delivery(&self) -> Value {
        crate::rule_outbox::flush(&self.daemon.store, HUB, &self.hub).await;
        let done = WorkDone {
            id: self.work.clone(),
            agent: Some(self.agent.0.clone()),
            prompts_observed: crate::factory_actions::prompts_observed(
                &self.daemon.store,
                &self.agent,
            ),
            ..WorkDone::default()
        };
        self.hub.machine_work_done(&done).await.unwrap();
        json!(self.hub.factory().await.unwrap())["deliveries"][0].clone()
    }

    async fn noted(&self) -> Vec<(String, String)> {
        crate::rule_outbox::flush(&self.daemon.store, HUB, &self.hub).await;
        let log = self.hub.work_item(TICKET).await.unwrap().log;
        let of = |detail: &Value, field: &str| detail[field].as_str().unwrap().to_owned();
        let mut noted: Vec<_> = log
            .iter()
            .filter(|e| e.kind == "action")
            .map(|e| (of(&e.detail, "kind"), of(&e.detail, "actor")))
            .collect();
        noted.sort();
        noted
    }
}

fn pairs(want: &[(&str, &str)]) -> Vec<(String, String)> {
    want.iter()
        .map(|(kind, actor)| ((*kind).to_owned(), (*actor).to_owned()))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_prompt_from_the_app_reaches_the_factory_view_as_an_owner_intervention() {
    let ticket = Ticket::new().await;
    let agent = &ticket.agent;
    let mut app = Client::connect(&ticket.daemon, PROTOCOL_VERSION, Some(Origin::Owner)).await;
    let itself = Origin::Agent(agent.clone());
    let mut cli = Client::connect(&ticket.daemon, PROTOCOL_VERSION, Some(itself)).await;
    app.prompt(agent, "use the blue one").await;
    cli.prompt(agent, "from an agent").await;
    app.send(ClientRequest::DeclareOrigin {
        origin: Origin::Automatic,
    })
    .await;
    app.prompt(agent, "the pipeline failed").await;
    app.send(ClientRequest::DeclareOrigin {
        origin: Origin::Owner,
    })
    .await;
    let want = [
        ("message", "agent"),
        ("message", "automatic"),
        ("message", "owner"),
    ];
    assert_eq!(ticket.noted().await, pairs(&want));

    app.ask(ClientRequest::AcpEditQueued {
        req_id: 1,
        agent: agent.clone(),
        id: QueueId(ticket.queued()[0]),
        text: "edited".into(),
    })
    .await;
    assert_eq!(ticket.noted().await, pairs(&want));

    let delivery = ticket.delivery().await;
    assert_eq!(delivery["interventions"], 1, "{delivery}");
    assert_eq!(delivery["interventions_gap"], Value::Null);
    let log = json!(ticket.hub.work_item(TICKET).await.unwrap().log).to_string();
    assert!(!log.contains("blue one"), "{log}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reply_to_a_question_of_the_agent_is_an_answer() {
    let ticket = Ticket::new().await;
    let mut app = Client::connect(&ticket.daemon, PROTOCOL_VERSION, Some(Origin::Owner)).await;
    let asks = |kind| FeedbackRequest {
        kind,
        title: "Which colour?".into(),
        detail: None,
        options: Vec::new(),
        always_allow: false,
        form: None,
        request_id: String::new(),
        pending_count: 0,
    };
    let daemon = &ticket.daemon;
    daemon.set_feedback_request(&ticket.agent, asks(FeedbackKind::Question));
    app.prompt(&ticket.agent, "blue").await;
    daemon.set_feedback_request(&ticket.agent, asks(FeedbackKind::Permission));
    app.prompt(&ticket.agent, "stop editing that file").await;
    let want = [("answer", "owner"), ("message", "owner")];
    assert_eq!(ticket.noted().await, pairs(&want));
    assert_eq!(ticket.delivery().await["interventions"], 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_that_does_not_say_who_acts_is_never_the_owner() {
    let ticket = Ticket::new().await;
    let stranger = Origin::Agent(AgentId("no-such-agent".into()));
    for (protocol, origin) in [
        (SCOPED_CHANNEL_PROTOCOL_VERSION, None),
        (PROTOCOL_VERSION, None),
        (PROTOCOL_VERSION, Some(stranger)),
    ] {
        let mut client = Client::connect(&ticket.daemon, protocol, origin).await;
        client.prompt(&ticket.agent, "hello").await;
    }
    assert_eq!(ticket.noted().await, pairs(&[("message", "unknown"); 3]));
    let delivery = ticket.delivery().await;
    assert_eq!(delivery["interventions"], Value::Null, "{delivery}");
    assert_eq!(delivery["interventions_gap"], "actor_unknown");
}

impl Ticket {
    fn queued(&self) -> Vec<u64> {
        let state = self.daemon.acp_session(&self.agent);
        state.queue.iter().map(|queued| queued.id.0).collect()
    }
}
