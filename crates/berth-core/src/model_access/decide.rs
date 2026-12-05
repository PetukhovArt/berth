use std::fmt;

use super::{
    AccessKind, Ask, Choice, EffectivePolicy, ModelAccount, Requested, StartedBy, WorkspaceRef,
};
use crate::agent::AgentKind;
use crate::host_text::plain;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub workspace: Option<WorkspaceRef>,
    pub reason: RefusalReason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefusalReason {
    PersonalNotAllowed {
        accounts: Vec<String>,
    },
    PersonalForWorkspaceRule {
        accounts: Vec<String>,
    },
    AccountNotUsable {
        account: String,
        agent_kind: AgentKind,
        accounts: Vec<String>,
    },
    ModelNotServed {
        account: String,
        model: String,
        models: Vec<String>,
    },
    NoAccount {
        agent_kind: AgentKind,
    },
    AccountNeeded {
        accounts: Vec<String>,
    },
    PreferenceNotAllowed {
        prefer: Vec<AccessKind>,
        agent_kind: AgentKind,
        allowed: Vec<AccessKind>,
    },
}

pub fn preferred(
    policy: &EffectivePolicy,
    accounts: &[ModelAccount],
    agent_kind: AgentKind,
    prefer: &[AccessKind],
) -> Result<Option<Requested>, Refusal> {
    if prefer.is_empty() {
        return Ok(None);
    }
    for kind in prefer {
        if !policy.allows(*kind) {
            continue;
        }
        if *kind == AccessKind::Personal {
            return Ok(Some(Requested::Personal));
        }
        let open = accounts.iter().find(|account| {
            account.kind == *kind && policy.admits(account) && account.api.serves(agent_kind)
        });
        if let Some(account) = open {
            return Ok(Some(Requested::Account(account.name.clone())));
        }
    }
    Err(Refusal {
        workspace: policy.workspace.clone(),
        reason: RefusalReason::PreferenceNotAllowed {
            prefer: prefer.to_vec(),
            agent_kind,
            allowed: policy.kinds.clone(),
        },
    })
}

pub fn decide(
    policy: &EffectivePolicy,
    accounts: &[ModelAccount],
    ask: &Ask,
) -> Result<Choice, Refusal> {
    let usable: Vec<&ModelAccount> = accounts
        .iter()
        .filter(|account| policy.admits(account) && account.api.serves(ask.agent_kind))
        .collect();
    let names = || -> Vec<String> { usable.iter().map(|a| a.name.clone()).collect() };
    let refuse = |reason: RefusalReason| Refusal {
        workspace: policy.workspace.clone(),
        reason,
    };
    let by_rule = matches!(
        ask.started_by,
        StartedBy::WorkspaceRule | StartedBy::Sandbox
    );
    let personal = !by_rule && policy.allows(AccessKind::Personal);
    match &ask.access {
        Some(Requested::Personal) if personal => Ok(Choice::Personal),
        Some(Requested::Personal) if by_rule => {
            Err(refuse(RefusalReason::PersonalForWorkspaceRule {
                accounts: names(),
            }))
        }
        Some(Requested::Personal) => Err(refuse(RefusalReason::PersonalNotAllowed {
            accounts: names(),
        })),
        Some(Requested::Account(name)) => match usable.iter().find(|a| &a.name == name) {
            Some(account) => serve(account, ask).map_err(refuse),
            None => Err(refuse(RefusalReason::AccountNotUsable {
                account: name.clone(),
                agent_kind: ask.agent_kind,
                accounts: names(),
            })),
        },
        None => {
            let default = policy
                .default_account
                .as_deref()
                .and_then(|name| usable.iter().find(|a| a.name == name));
            if let Some(account) = default {
                return serve(account, ask).map_err(refuse);
            }
            if personal {
                return Ok(Choice::Personal);
            }
            match usable.as_slice() {
                [] => Err(refuse(RefusalReason::NoAccount {
                    agent_kind: ask.agent_kind,
                })),
                [only] => serve(only, ask).map_err(refuse),
                _ => Err(refuse(RefusalReason::AccountNeeded { accounts: names() })),
            }
        }
    }
}

fn serve(account: &ModelAccount, ask: &Ask) -> Result<Choice, RefusalReason> {
    match &ask.model {
        Some(model) if !account.serves_model(model) => Err(RefusalReason::ModelNotServed {
            account: account.name.clone(),
            model: model.clone(),
            models: account.models.clone(),
        }),
        _ => Ok(Choice::Account(account.clone())),
    }
}

fn listed(names: &[String]) -> String {
    names
        .iter()
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn pick(accounts: &[String]) -> String {
    if accounts.is_empty() {
        crate::host_text!(
            "modelAccess.pickNone",
            "no team account is open to you here"
        )
    } else {
        crate::host_text!(
            "modelAccess.pick",
            "pick {accounts}",
            accounts = listed(accounts)
        )
    }
}

impl Refusal {
    pub fn text(&self) -> String {
        let scope = match &self.workspace {
            Some(workspace) => crate::host_text!(
                "modelAccess.workspace",
                "Workspace `{name}`",
                name = workspace.name
            ),
            None => crate::host_text!("modelAccess.organization", "the Organization"),
        };
        match &self.reason {
            RefusalReason::PersonalNotAllowed { accounts } => crate::host_text!(
                "modelAccess.personalNotAllowed",
                "Your own sign-in is not allowed for agents in {scope}: {pick}",
                scope = scope,
                pick = pick(accounts)
            ),
            RefusalReason::PersonalForWorkspaceRule { accounts } => crate::host_text!(
                "modelAccess.personalForWorkspaceRule",
                "An agent a workspace rule starts in {scope} runs on a team account, never on your own sign-in: {pick}",
                scope = scope,
                pick = pick(accounts)
            ),
            RefusalReason::AccountNotUsable {
                account,
                agent_kind,
                accounts,
            } => crate::host_text!(
                "modelAccess.accountNotUsable",
                "Account `{account}` is not open to {agent_kind} agents in {scope}: {pick}",
                account = account,
                agent_kind = agent_kind.as_str(),
                scope = scope,
                pick = pick(accounts)
            ),
            RefusalReason::ModelNotServed {
                account,
                model,
                models,
            } => crate::host_text!(
                "modelAccess.modelNotServed",
                "Account `{account}` in {scope} does not serve model `{model}`: it serves {models}",
                account = account,
                scope = scope,
                model = model,
                models = listed(models)
            ),
            RefusalReason::NoAccount { agent_kind } => crate::host_text!(
                "modelAccess.noAccount",
                "No team account serves {agent_kind} agents in {scope}, and these agents may not run on your own sign-in",
                agent_kind = agent_kind.as_str(),
                scope = scope
            ),
            RefusalReason::AccountNeeded { accounts } => crate::host_text!(
                "modelAccess.accountNeeded",
                "Several team accounts are open in {scope} and none is the default: {pick}",
                scope = scope,
                pick = pick(accounts)
            ),
            RefusalReason::PreferenceNotAllowed {
                prefer,
                agent_kind,
                allowed,
            } => crate::host_text!(
                "modelAccess.preferenceNotAllowed",
                "The Definition prefers {prefer}, and none of them is open to {agent_kind} agents in {scope}, which allows {allowed}",
                prefer = kinds(prefer),
                agent_kind = agent_kind.as_str(),
                scope = scope,
                allowed = kinds(allowed)
            ),
        }
    }
}

fn kinds(kinds: &[AccessKind]) -> String {
    let names: Vec<String> = kinds.iter().map(|kind| kind.as_str().to_owned()).collect();
    listed(&names)
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&plain(&self.text()))
    }
}

impl std::error::Error for Refusal {}
