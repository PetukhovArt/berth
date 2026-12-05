use std::future::Future;

use anyhow::Result;
use berth_core::AgentKind;
use berth_hub::client::HubClient;
use berth_hub::LeaseAsk;

use super::lease::Leased;

#[derive(Clone)]
struct Dispatch {
    hub_key: String,
    hub: HubClient,
    key: String,
    by_work: bool,
}

tokio::task_local! {
    static DISPATCH: Dispatch;
}

pub(crate) async fn leased_by_dispatch<F: Future>(
    hub_key: &str,
    hub: &HubClient,
    key: &str,
    start: F,
) -> F::Output {
    leased_in(hub_key, hub, key, false, start).await
}

pub(crate) async fn leased_by_work<F: Future>(
    hub_key: &str,
    hub: &HubClient,
    work: &str,
    start: F,
) -> F::Output {
    leased_in(hub_key, hub, work, true, start).await
}

async fn leased_in<F: Future>(
    hub_key: &str,
    hub: &HubClient,
    key: &str,
    by_work: bool,
    start: F,
) -> F::Output {
    let dispatch = Dispatch {
        hub_key: hub_key.to_owned(),
        hub: hub.clone(),
        key: key.to_owned(),
        by_work,
    };
    DISPATCH.scope(dispatch, start).await
}

pub(super) async fn take_for_dispatch(
    agent_kind: AgentKind,
    model: Option<&str>,
) -> Option<Result<Leased>> {
    let dispatch = DISPATCH.try_with(Dispatch::clone).ok()?;
    let ask = LeaseAsk {
        account: None,
        project: None,
        agent_kind,
        model: model.map(str::to_owned),
        dispatch: (!dispatch.by_work).then(|| dispatch.key.clone()),
        work: dispatch.by_work.then(|| dispatch.key.clone()),
    };
    Some(dispatch.hub.models_lease(&ask).await.map(|lease| Leased {
        hub_key: dispatch.hub_key,
        lease,
    }))
}
