use std::sync::Arc;
use std::time::Duration;

use berth_core::acp::{AcpItem, FeedbackAnswer, QueueId};
use berth_core::blueprint;
use berth_core::codec::{read_frame, write_frame};
use berth_core::rules::filter::RuleEvent;
use berth_core::transport::Stream;
use berth_core::watcher::Source;
use berth_core::{
    AgentId, ClientRequest, FeedbackKind, FeedbackRequest, Origin, ServerEvent, SessionRef,
    PROTOCOL_VERSION, SCOPED_CHANNEL_PROTOCOL_VERSION,
};
use berth_hub::client::HubClient;
use berth_hub::{MachineRegistration, Requester, WorkDone, RULE_TAG};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::driver::{REWIND, STEER, STEER_REJECTED};
use super::mock::mock_agent_args;
use super::providers::AcpProvider;
use super::replay::daemon_in;
use super::wire::DaemonHost;
use crate::channel_posts::{save_pending, Pending};
use crate::embedded_hub::KEY as HUB;
use crate::factory_actions::Delivered;
use crate::pty::{PtySession, SpawnSpec, DEFAULT_COLS, DEFAULT_ROWS};
use crate::registry::Daemon;
use crate::status::HookEvent;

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

    async fn refused(&mut self, why: &str) {
        loop {
            match read_frame::<ServerEvent, _>(&mut self.0).await.unwrap() {
                Some(ServerEvent::Error { message, .. }) => {
                    return assert!(message.contains(why), "{message}")
                }
                Some(ServerEvent::Ack { req_id: 1, .. }) => panic!("the request was accepted"),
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

async fn posted_by_a_rule(client: &HubClient, channel: &str, text: &str) -> berth_hub::Event {
    let rule = json!({"v":1,"name":"says","trigger":{"on":"app.called"},
        "reaction":{"steps":[{"post":{"channel":channel,"text":text}}]}});
    client.publish_rule(&rule).await.unwrap();
    let called = RuleEvent {
        id: "said".into(),
        source: Source::new("app", ""),
        at_ms: 1,
        kind: "app.called".into(),
        payload: json!({}),
    };
    client.rule_inbound(&called).await.unwrap();
    for _ in 0..100 {
        let posts = client.read(channel, 0, None).await.unwrap();
        if let Some(post) = posts.into_iter().find(|p| p.has_tag(RULE_TAG)) {
            return post;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the rule did not post");
}

impl Ticket {
    async fn new() -> Self {
        Self::with_agent_that(&[]).await
    }

    async fn with_agent_that(acts: &[Value]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (_served, hub) = crate::hub_rules::tests::test_hub(dir.path(), "embedded").await;
        let work = place(&hub).await;
        let (daemon, worktree, _) = daemon_in(dir.path()).await.unwrap();
        let script = dir.path().join("agent.json");
        let mut steps = vec![
            json!({"expect": "initialize", "result": {"protocolVersion": 1, "agentCapabilities": {}}}),
            json!({"expect": "session/new", "result": {"sessionId": "mock-1"}}),
        ];
        steps.extend_from_slice(acts);
        steps.push(json!({"expect": "never"}));
        std::fs::write(&script, json!(steps).to_string()).unwrap();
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

    fn in_a_single_session(&self) {
        let conn = self.daemon.store.conn();
        conn.execute("DELETE FROM agent_roles", []).unwrap();
        drop(conn);
        let requester = Requester {
            member: "ann".into(),
            name: "ann".into(),
        };
        crate::machine_work::remember_placement(
            &self.daemon.store,
            &self.agent,
            HUB,
            &self.work,
            &requester,
            berth_core::machines::Isolation::Host,
        )
        .unwrap();
    }

    fn unsent(&self) -> i64 {
        let conn = self.daemon.store.conn();
        conn.query_row("SELECT COUNT(*) FROM rule_outbox", [], |r| r.get(0))
            .unwrap()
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
async fn a_prompt_is_an_answer_only_when_it_closes_a_posted_question() {
    let ticket = Ticket::new().await;
    let mut app = Client::connect(&ticket.daemon, PROTOCOL_VERSION, Some(Origin::Owner)).await;
    let (daemon, agent) = (&ticket.daemon, &ticket.agent);
    let question = Pending {
        channel: "notes".into(),
        seq: 1,
        agent: agent.clone(),
        member: "lead".into(),
        title: "Which colour?".into(),
        options: Vec::new(),
    };
    save_pending(&daemon.store, HUB, &question).unwrap();
    let from_telegram = daemon.deliver_owner_prompt(agent, "by the way");
    from_telegram.await.unwrap();
    app.prompt(agent, "/status").await;
    assert_eq!(daemon.open_questions(agent), [question]);
    app.prompt(agent, "blue").await;
    while !daemon.open_questions(agent).is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    app.prompt(agent, "stop editing that file").await;
    let want = [
        ("answer", "owner"),
        ("message", "owner"),
        ("message", "owner"),
    ];
    assert_eq!(ticket.noted().await, pairs(&want));
    assert_eq!(ticket.delivery().await["interventions"], 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_that_berth_handles_counts_only_for_what_it_does_to_the_agent() {
    let ticket = Ticket::with_agent_that(&[
        json!({"expect": "session/new", "result": {"sessionId": "mock-2"}}),
        json!({"expect": "session/prompt"}),
    ])
    .await;
    let mut app = Client::connect(&ticket.daemon, PROTOCOL_VERSION, Some(Origin::Owner)).await;
    let agent = &ticket.agent;
    for command in [
        "/status",
        "/context",
        "/usage",
        "/model",
        "/rename lead",
        "/stop",
    ] {
        app.prompt(agent, command).await;
    }
    assert_eq!(ticket.noted().await, pairs(&[]));
    app.prompt(agent, "/clear").await;
    app.prompt(agent, "go on").await;
    app.prompt(agent, "/clear").await;
    app.prompt(agent, "/stop").await;
    let want = [("message", "owner"), ("rewind", "owner"), ("stop", "owner")];
    assert_eq!(ticket.noted().await, pairs(&want));
    assert_eq!(ticket.delivery().await["interventions"], 3);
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_prompt_to_a_single_session_and_to_the_one_that_takes_over_is_counted() {
    let ticket = Ticket::new().await;
    ticket.in_a_single_session();
    let mut app = Client::connect(&ticket.daemon, PROTOCOL_VERSION, Some(Origin::Owner)).await;
    app.prompt(&ticket.agent, "use the blue one").await;
    let next = AgentId("next".into());
    let lead = ticket.daemon.store.get_agent(&ticket.agent).unwrap();
    let worktree = lead.unwrap().worktree_id.0;
    crate::registry::tests::seed_agent(&ticket.daemon, "next", &worktree, None);
    ticket
        .daemon
        .store
        .set_routed_from(&next, &ticket.agent)
        .unwrap();
    let by = berth_hub::FactoryActor::Owner;
    let daemon = &ticket.daemon;
    daemon.note_delivered(&next, Delivered::Prompt, false, by);
    assert_eq!(ticket.noted().await, pairs(&[("message", "owner"); 2]));
    let delivery = ticket.delivery().await;
    assert_eq!(delivery["interventions"], 2, "{delivery}");

    ticket.daemon.note_raw_keys(&next, b"h", by);
    let delivery = ticket.delivery().await;
    assert_eq!(delivery["interventions_gap"], "session_unobservable");
}

async fn hub_without_actions() -> HubClient {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let version = json!({"protocol": berth_hub::HUB_PROTOCOL, "version": "0.1.0",
        "accepts": [berth_hub::HUB_PROTOCOL], "capabilities": ["rules"]});
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut request = vec![0; 64 * 1024];
            let read = stream.read(&mut request).await.unwrap_or(0);
            let body = if request[..read].starts_with(b"GET /version") {
                version.to_string()
            } else {
                json!({"taken": 0}).to_string()
            };
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all((head + &body).as_bytes()).await;
        }
    });
    HubClient::new(&url, "token").unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_action_waits_until_the_hub_can_record_it() {
    let ticket = Ticket::new().await;
    let mut app = Client::connect(&ticket.daemon, PROTOCOL_VERSION, Some(Origin::Owner)).await;
    app.prompt(&ticket.agent, "use the blue one").await;
    let other = RuleEvent {
        id: "other".into(),
        source: Source::new("tracker", ""),
        at_ms: 1,
        kind: "tracker.issue_edited".into(),
        payload: json!({}),
    };
    crate::rule_outbox::queue(&ticket.daemon.store, &other).unwrap();
    let older = hub_without_actions().await;
    crate::rule_outbox::flush(&ticket.daemon.store, HUB, &older).await;
    assert_eq!(ticket.unsent(), 1);
    assert_eq!(ticket.delivery().await["interventions"], 1);
    assert_eq!(ticket.unsent(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn actions_dropped_from_a_full_outbox_make_the_figure_unknown() {
    let ticket = Ticket::new().await;
    for _ in 0..150 {
        let by = berth_hub::FactoryActor::Owner;
        let daemon = &ticket.daemon;
        daemon.note_delivered(&ticket.agent, Delivered::Prompt, false, by);
    }
    assert!(ticket.unsent() <= 101, "{}", ticket.unsent());
    let delivery = ticket.delivery().await;
    assert_eq!(delivery["interventions"], Value::Null);
    assert_eq!(delivery["interventions_gap"], "session_unobservable");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_channel_message_is_recorded_with_its_place_and_a_promoted_one_has_no_known_author() {
    for promoted in [false, true] {
        let ticket = Ticket::new().await;
        let store = &ticket.daemon.store;
        let agent = ticket.hub.register_agent(ticket.agent.as_str(), None);
        let agent = agent.await.unwrap();
        ticket.hub.create_channel("notes").await.unwrap();
        let tags = [vec!["p".to_owned(), agent]];
        let kind = berth_hub::KIND_MESSAGE;
        let posted = ticket.hub.publish("notes", kind, "use blue", &tags, None);
        let seq = posted.await.unwrap().seq;
        let mut mentions = ticket.hub.mentions(0).await.unwrap();
        if promoted {
            mentions[0].from_owner = false;
            mentions[0].event.author = "somebody".into();
            mentions[0].event.seq += 1000;
        }
        crate::team_pending::promote(store, HUB, &mentions).unwrap();
        ticket.daemon.deliver_pending(&ticket.hub, HUB, 5).await;
        let want = if promoted { "unknown" } else { "owner" };
        assert_eq!(ticket.noted().await, pairs(&[("message", want)]));
        let log = ticket.hub.work_item(TICKET).await.unwrap().log;
        let noted = log.iter().find(|e| e.kind == "action").unwrap();
        let place = if promoted { seq + 1000 } else { seq };
        assert_eq!(
            noted.detail["message"],
            json!({"channel":"notes","seq":place})
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_action_reaches_the_hub_without_waiting_for_the_next_poll() {
    let ticket = Ticket::new().await;
    let hub = ticket.hub.clone();
    let hubs_of = Arc::new(move || crate::rule_hubs::RuleHubs {
        embedded: Ok(hub.clone()),
        team: None,
    });
    let sending = tokio::spawn(ticket.daemon.clone().send_factory_actions(hubs_of));
    let mut app = Client::connect(&ticket.daemon, PROTOCOL_VERSION, Some(Origin::Owner)).await;
    app.prompt(&ticket.agent, "use the blue one").await;
    let sent = tokio::time::timeout(Duration::from_secs(4), async {
        while ticket.unsent() > 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    sent.await.expect("the action was sent at once");
    let log = ticket.hub.work_item(TICKET).await.unwrap().log;
    assert_eq!(log.iter().filter(|e| e.kind == "action").count(), 1);
    ticket.daemon.shutdown.cancel();
    sending.await.unwrap();
}

async fn asked(ticket: &Ticket) -> FeedbackRequest {
    for _ in 0..200 {
        if let Some((_, request)) = ticket.daemon.feedback.all().into_iter().next() {
            return request;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the agent asked nothing");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_in_the_question_form_is_recorded_once_and_a_permission_is_not_an_answer() {
    let ask = |id: u32, method: &str, params: Value| json!({"send": {"jsonrpc": "2.0", "id": id, "method": method, "params": params}});
    let ticket = Ticket::with_agent_that(&[
        json!({"expect": "session/prompt"}),
        ask(
            100,
            "elicitation/create",
            json!({"mode": "form", "message": "Which colour?", "requestedSchema": {
                "type": "object", "properties": {
                    "colour": {"type": "string", "title": "Colour", "enum": ["red", "blue"]}}}}),
        ),
        json!({"await_response": true}),
        ask(
            101,
            "session/request_permission",
            json!({"toolCall": {"toolCallId": "t1", "title": "Edit"},
                "options": [{"optionId": "yes", "name": "Allow", "kind": "allow_once"}]}),
        ),
        json!({"await_response": true}),
    ])
    .await;
    let mut app = Client::connect(&ticket.daemon, PROTOCOL_VERSION, Some(Origin::Owner)).await;
    app.prompt(&ticket.agent, "go on").await;
    let answer = |answer, request: &FeedbackRequest| ClientRequest::AnswerFeedback {
        req_id: 1,
        agent: ticket.agent.clone(),
        answer,
        request_id: Some(request.request_id.clone()),
    };
    let question = asked(&ticket).await;
    assert_eq!(question.kind, FeedbackKind::Question);
    app.prompt(&ticket.agent, "add tests").await;
    let form = [("colour".to_owned(), vec!["blue".to_owned()])].into();
    app.ask(answer(FeedbackAnswer::Form(form), &question)).await;
    let mut permission = asked(&ticket).await;
    while permission.kind == FeedbackKind::Question {
        permission = asked(&ticket).await;
    }
    app.ask(answer(FeedbackAnswer::Option(0), &permission))
        .await;
    let want = [
        ("answer", "owner"),
        ("message", "owner"),
        ("message", "owner"),
    ];
    assert_eq!(ticket.noted().await, pairs(&want));
    let delivery = ticket.delivery().await;
    assert_eq!(delivery["owner_answers"], 1, "{delivery}");
    assert_eq!(delivery["interventions"], 2, "{delivery}");
}

async fn ticket_with_an_open_form() -> Ticket {
    let ticket = Ticket::with_agent_that(&[
        json!({"expect": "session/prompt"}),
        json!({"send": {"jsonrpc": "2.0", "id": 100, "method": "elicitation/create",
            "params": {"mode": "form", "message": "Which colour?", "requestedSchema": {
                "type": "object", "properties": {
                    "colour": {"type": "string", "title": "Colour", "enum": ["red", "blue"]}}}}}}),
    ])
    .await;
    let agent = &ticket.agent;
    ticket.daemon.deliver_prompt(agent, "go on").await.unwrap();
    asked(&ticket).await;
    ticket
}

async fn posted_question(ticket: &Ticket, agent: &AgentId, answer: &str) -> (Pending, i64) {
    let hub = &ticket.hub;
    let member = hub.register_agent(agent.as_str(), None).await.unwrap();
    hub.create_channel("notes").await.unwrap();
    let kind = berth_hub::KIND_REQUEST;
    let posted = hub.publish("notes", kind, "Which colour?", &[], Some(&member));
    let seq = posted.await.unwrap().seq;
    let to_it = [vec!["e".to_owned(), seq.to_string()]];
    let answered = hub.publish("notes", berth_hub::KIND_ANSWER, answer, &to_it, None);
    let question = Pending {
        channel: "notes".into(),
        seq,
        agent: agent.clone(),
        member,
        title: "Which colour?".into(),
        options: Vec::new(),
    };
    save_pending(&ticket.daemon.store, HUB, &question).unwrap();
    (question, answered.await.unwrap().seq)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_telegram_choice_and_an_answer_to_a_posted_question_are_one_answer_each() {
    let ticket = ticket_with_an_open_form().await;
    let (daemon, hub, agent) = (&ticket.daemon, &ticket.hub, &ticket.agent);
    daemon.answer_option(agent, 1).await.unwrap();
    let (question, _) = posted_question(&ticket, agent, "blue").await;
    let owner = hub.me().await.unwrap().id;
    daemon.settle_posted(hub, &owner, HUB, question).await;
    assert!(daemon.open_questions(agent).is_empty());
    assert_eq!(ticket.noted().await, pairs(&[("answer", "owner"); 2]));
    let delivery = ticket.delivery().await;
    assert_eq!(delivery["owner_answers"], 2, "{delivery}");
    assert_eq!(delivery["interventions"], 0, "{delivery}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_during_a_turn_counts_once_whether_the_agent_takes_it_or_it_is_queued() {
    let ticket = Ticket::with_agent_that(&[
        json!({"expect": "session/prompt"}),
        json!({"expect": STEER, "result": {}}),
        json!({"expect": STEER, "error": {"code": STEER_REJECTED, "message": "not now"}}),
    ])
    .await;
    let agent = &ticket.agent;
    let mut app = Client::connect(&ticket.daemon, PROTOCOL_VERSION, Some(Origin::Owner)).await;
    app.prompt(agent, "go on").await;
    let live = ticket.daemon.acp.get(agent).unwrap();
    live.state.lock().unwrap().caps.steer = true;
    app.prompt(agent, "use the blue one").await;
    assert!(ticket.queued().is_empty());
    assert_eq!(ticket.noted().await, pairs(&[("message", "owner"); 2]));
    app.prompt(agent, "add tests").await;
    assert_eq!(ticket.queued().len(), 1);
    assert_eq!(ticket.noted().await, pairs(&[("message", "owner"); 3]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rewind_in_the_app_counts_once() {
    let ticket = Ticket::with_agent_that(&[
        json!({"expect": "session/prompt", "result": {"stopReason": "end_turn"}}),
        json!({"expect": REWIND, "result": {"sessionId": "mock-2"}}),
    ])
    .await;
    ticket.in_a_single_session();
    let (daemon, agent) = (&ticket.daemon, &ticket.agent);
    let mut app = Client::connect(daemon, PROTOCOL_VERSION, Some(Origin::Owner)).await;
    app.prompt(agent, "go on").await;
    let live = daemon.acp.get(agent).unwrap();
    live.state.lock().unwrap().caps.rewind = true;
    while live.turn_open.load(std::sync::atomic::Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let history = daemon.acp_transcript(agent, 0).unwrap();
    let is_prompt = |item: &AcpItem| matches!(item, AcpItem::User { .. });
    let seq = history.iter().find(|at| is_prompt(&at.item)).unwrap().seq;
    let agent = agent.clone();
    let rewind = ClientRequest::AcpRewind {
        req_id: 1,
        agent,
        seq,
    };
    app.ask(rewind).await;
    let want = [("message", "owner"), ("rewind", "owner")];
    assert_eq!(ticket.noted().await, pairs(&want));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mention_typed_into_a_terminal_counts_once_and_a_command_makes_it_unknown() {
    let ticket = Ticket::new().await;
    let (daemon, hub) = (&ticket.daemon, &ticket.hub);
    let worktree = daemon.store.get_agent(&ticket.agent).unwrap().unwrap();
    let next = AgentId("next".into());
    crate::registry::tests::seed_agent(daemon, "next", &worktree.worktree_id.0, None);
    daemon.store.set_routed_from(&next, &ticket.agent).unwrap();
    #[cfg(windows)]
    let (program, args) = ("findstr.exe", vec!["x".to_owned()]);
    #[cfg(not(windows))]
    let (program, args) = ("cat", Vec::new());
    let session = PtySession::spawn(
        SessionRef::Agent(next.clone()),
        SpawnSpec {
            program: program.into(),
            args,
            cwd: std::env::temp_dir(),
            env: vec![],
            scrub_env: Vec::new(),
            cols: DEFAULT_COLS,
            rows: DEFAULT_ROWS,
        },
    )
    .unwrap();
    daemon.install_session(session.clone());
    daemon.apply_hook_event(&next, HookEvent::Stop, None);
    let (question, _) = posted_question(&ticket, &next, "later").await;
    let to_it = [vec!["p".to_owned(), question.member.clone()]];
    let mut seen = 0;
    for (text, want) in [
        ("use blue", vec![("answer", "owner")]),
        ("add tests", vec![("answer", "owner"), ("message", "owner")]),
        (
            "/compact",
            vec![
                ("answer", "owner"),
                ("message", "owner"),
                ("unobserved", "unknown"),
            ],
        ),
    ] {
        let kind = berth_hub::KIND_MESSAGE;
        let sent = hub.publish("notes", kind, text, &to_it, None).await;
        let mentions = hub.mentions(seen).await.unwrap();
        seen = sent.unwrap().seq;
        crate::team_pending::queue(&daemon.store, HUB, &mentions).unwrap();
        daemon.deliver_pending(hub, HUB, 5).await;
        assert!(daemon.open_questions(&next).is_empty());
        assert_eq!(ticket.noted().await, pairs(&want), "{text}");
    }
    session.kill();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_from_a_channel_carries_its_place_so_the_hub_can_check_who_wrote_it() {
    let ticket = ticket_with_an_open_form().await;
    let (daemon, hub, agent) = (&ticket.daemon, &ticket.hub, &ticket.agent);
    let form = asked(&ticket).await;
    let (posted, answer) = posted_question(&ticket, agent, "2").await;
    crate::channel_requests::tests::take_answers_to(daemon, hub, HUB, form, &posted).await;
    assert_eq!(ticket.noted().await, pairs(&[("answer", "owner")]));
    let log = hub.work_item(TICKET).await.unwrap().log;
    let noted = log.iter().find(|e| e.kind == "action").unwrap();
    let place = json!({"channel": "notes", "seq": answer});
    assert_eq!(noted.detail["message"], place);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_post_by_a_rule_reaches_the_coordinator_as_automation_and_the_owners_as_the_owners() {
    let ticket = Ticket::with_agent_that(&[json!({"expect": "session/prompt"})]).await;
    let (daemon, hub, agent) = (&ticket.daemon, &ticket.hub, &ticket.agent);
    let kind = berth_hub::KIND_MESSAGE;
    hub.create_channel(TICKET).await.unwrap();
    let failure = posted_by_a_rule(hub, TICKET, "Rule `triage` failed").await;
    crate::front_door::to_coordinator(daemon, agent, &failure)
        .await
        .unwrap();
    assert_eq!(ticket.noted().await, pairs(&[("message", "automatic")]));
    assert_eq!(ticket.delivery().await["interventions"], 0);
    let told = json!(daemon.acp_transcript(agent, 0).unwrap()).to_string();
    assert!(
        told.contains("A Berth rule, not the owner, wrote"),
        "{told}"
    );

    let typed = hub.publish(TICKET, kind, "use blue", &[], None);
    let typed = typed.await.unwrap();
    crate::front_door::to_coordinator(daemon, agent, &typed)
        .await
        .unwrap();
    let want = [("message", "automatic"), ("message", "owner")];
    assert_eq!(ticket.noted().await, pairs(&want));
    assert_eq!(ticket.delivery().await["interventions"], 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mention_in_a_post_by_a_rule_is_not_an_owner_message() {
    let ticket = Ticket::new().await;
    let agent = ticket.hub.register_agent(ticket.agent.as_str(), None);
    agent.await.unwrap();
    ticket.hub.create_channel("notes").await.unwrap();
    let text = format!("@{} go on", ticket.agent.as_str());
    posted_by_a_rule(&ticket.hub, "notes", &text).await;
    let mentions = ticket.hub.mentions(0).await.unwrap();
    crate::team_pending::queue(&ticket.daemon.store, HUB, &mentions).unwrap();
    ticket.daemon.deliver_pending(&ticket.hub, HUB, 5).await;
    assert_eq!(ticket.noted().await, pairs(&[("message", "automatic")]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_that_failed_is_not_an_owner_action() {
    let ticket = Ticket::new().await;
    let mut app = Client::connect(&ticket.daemon, PROTOCOL_VERSION, Some(Origin::Owner)).await;
    let id = ticket.agent.clone();
    let on_agents = |sql: &str| ticket.daemon.store.conn().execute_batch(sql).unwrap();
    on_agents(
        "CREATE TRIGGER full BEFORE UPDATE ON agents
         BEGIN SELECT RAISE(ABORT, 'disk full'); END",
    );
    let end = || ClientRequest::EndAgent {
        req_id: 1,
        id: id.clone(),
    };
    app.send(end()).await;
    app.refused("disk full").await;
    assert_eq!(ticket.noted().await, pairs(&[]));
    on_agents("DROP TRIGGER full");
    app.ask(end()).await;
    assert_eq!(ticket.noted().await, pairs(&[("stop", "owner")]));
}
