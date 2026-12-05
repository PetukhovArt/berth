use super::secret::{tail, Keyring};
use super::{accounts, policies, text_of, AccountStatus, AccountView};
use crate::admin::{record, AuditAction};
use crate::org::workspace_exists;
use crate::rights::Refusal;
use crate::store::{now_ms, random_token, Store};
use berth_core::model_access::{AccessKind, AccessPolicy, ModelAccount, ModelApi, PolicyScope};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const PERSONAL: &str = "personal";

#[derive(Clone, Serialize, Deserialize)]
pub enum ModelChange {
    SetPolicy(AccessPolicy),
    ClearPolicy {
        scope: PolicyScope,
    },
    SaveAccount {
        #[serde(default)]
        id: Option<String>,
        account: ModelAccount,
        #[serde(default)]
        base_url: Option<String>,
    },
    SetSecret {
        account: String,
        secret: String,
    },
    SetAccountStatus {
        account: String,
        status: AccountStatus,
    },
    DeleteAccount {
        account: String,
    },
}

impl Store {
    pub(crate) fn apply_models(
        &mut self,
        actor: (&str, &str),
        change: ModelChange,
    ) -> Result<(), Refusal> {
        let tx = self.db.transaction()?;
        match change {
            ModelChange::SetPolicy(policy) => set_policy(&tx, actor, policy)?,
            ModelChange::ClearPolicy { scope } => clear_policy(&tx, actor, &scope)?,
            ModelChange::SaveAccount {
                id,
                account,
                base_url,
            } => save_account(&tx, actor, id, account, base_url)?,
            ModelChange::SetSecret { account, secret } => {
                set_secret(&tx, &self.keyring, actor, &account, &secret)?
            }
            ModelChange::SetAccountStatus { account, status } => {
                set_status(&tx, actor, &account, status)?
            }
            ModelChange::DeleteAccount { account } => delete_account(&tx, actor, &account)?,
        }
        tx.commit()?;
        Ok(())
    }
}

fn set_policy(db: &Connection, actor: (&str, &str), policy: AccessPolicy) -> Result<(), Refusal> {
    let mut kinds: Vec<AccessKind> = Vec::new();
    for kind in policy.kinds {
        if kind == AccessKind::Unknown {
            return Err(Refusal::Invalid(
                "a policy names an access kind this hub does not know: take personal, gateway or service_account".into(),
            ));
        }
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    if kinds.is_empty() {
        return Err(Refusal::Invalid(
            "a policy allows at least one access kind: clear it to allow every kind".into(),
        ));
    }
    if let PolicyScope::Workspace(id) = &policy.scope {
        workspace_exists(db, id)?;
    }
    let default_account = policy
        .default_account
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty());
    if let Some(name) = &default_account {
        let account = find(db, name)?;
        if !kinds.contains(&account.account.kind) {
            return Err(Refusal::Invalid(format!(
                "the default account `{name}` is a {}, which this policy does not allow",
                account.account.kind
            )));
        }
        if let PolicyScope::Workspace(id) = &policy.scope {
            let workspaces = &account.account.workspaces;
            if !workspaces.is_empty() && !workspaces.contains(id) {
                return Err(Refusal::Invalid(format!(
                    "the default account `{name}` is limited to other Workspaces than `{id}`"
                )));
            }
        }
    }
    let after = AccessPolicy {
        scope: policy.scope,
        kinds,
        default_account,
    };
    let before = policy_of(db, &after.scope)?;
    if before.as_ref() == Some(&after) {
        return Ok(());
    }
    let scope = after.scope.to_string();
    db.execute(
        "INSERT INTO model_access (scope, kinds, default_account, updated_by, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (scope) DO UPDATE SET kinds = excluded.kinds,
           default_account = excluded.default_account, updated_by = excluded.updated_by,
           updated_at = excluded.updated_at",
        params![
            scope,
            json_text(&after.kinds)?,
            after.default_account,
            actor.0,
            now_ms()
        ],
    )?;
    record(
        db,
        actor,
        AuditAction::ModelPolicySet,
        &scope,
        json!({ "before": before, "after": after }),
    )?;
    Ok(())
}

fn clear_policy(db: &Connection, actor: (&str, &str), scope: &PolicyScope) -> Result<(), Refusal> {
    let before = policy_of(db, scope)?
        .ok_or_else(|| Refusal::NotFound(format!("no policy for `{scope}`")))?;
    let scope = scope.to_string();
    db.execute("DELETE FROM model_access WHERE scope = ?1", [&scope])?;
    record(
        db,
        actor,
        AuditAction::ModelPolicySet,
        &scope,
        json!({ "before": before, "after": null }),
    )?;
    Ok(())
}

fn save_account(
    db: &Connection,
    actor: (&str, &str),
    id: Option<String>,
    mut account: ModelAccount,
    base_url: Option<String>,
) -> Result<(), Refusal> {
    account.name = account.name.trim().to_owned();
    check_name(&account.name)?;
    match account.kind {
        AccessKind::Gateway | AccessKind::ServiceAccount => {}
        AccessKind::Personal => {
            return Err(Refusal::Invalid(
                "a Model Account is a gateway or a service account: `personal` is each member's own sign-in".into(),
            ))
        }
        AccessKind::Unknown => {
            return Err(Refusal::Invalid(
                "a Model Account's kind is gateway or service_account".into(),
            ))
        }
    }
    if account.api == ModelApi::Unknown {
        return Err(Refusal::Invalid(
            "a Model Account's api is `anthropic`, the only one this hub knows".into(),
        ));
    }
    let base_url = base_url
        .map(|url| url.trim().to_owned())
        .filter(|url| !url.is_empty());
    match (account.kind, &base_url) {
        (AccessKind::Gateway, None) => {
            return Err(Refusal::Invalid(format!(
                "the gateway `{}` needs a URL",
                account.name
            )))
        }
        (AccessKind::Gateway, Some(url)) => check_url(url)?,
        (_, Some(_)) => return Err(Refusal::Invalid(
            "a service account takes no URL: make it a gateway to send its calls through a proxy"
                .into(),
        )),
        _ => {}
    }
    for workspace in &account.workspaces {
        workspace_exists(db, workspace)?;
    }
    account.models = account
        .models
        .iter()
        .map(|m| m.trim().to_owned())
        .filter(|m| !m.is_empty())
        .collect();
    let before = match &id {
        Some(id) => Some(find_by_id(db, id)?),
        None => None,
    };
    let id = id.unwrap_or_else(|| format!("ma-{}", &random_token()[..12]));
    if let Some(other) = accounts(db)?
        .into_iter()
        .find(|a| a.account.name == account.name && a.id != id)
    {
        return Err(Refusal::Conflict(format!(
            "another Model Account `{}` has that name",
            other.account.name
        )));
    }
    let after = shape(&account, &base_url);
    let before_shape = before.as_ref().map(|b| shape(&b.account, &b.base_url));
    if before_shape.as_ref() == Some(&after) {
        return Ok(());
    }
    db.execute(
        "INSERT INTO model_accounts (id, name, kind, api, base_url, models, workspaces, rates, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT (id) DO UPDATE SET name = excluded.name, kind = excluded.kind,
           api = excluded.api, base_url = excluded.base_url, models = excluded.models,
           workspaces = excluded.workspaces, rates = excluded.rates",
        params![
            id,
            account.name,
            account.kind.as_str(),
            text_of(&account.api)?,
            base_url,
            json_text(&account.models)?,
            json_text(&account.workspaces)?,
            json_text(&account.rates)?,
            now_ms()
        ],
    )?;
    if let Some(before) = &before {
        if before.account.name != account.name {
            db.execute(
                "UPDATE model_access SET default_account = ?1 WHERE default_account = ?2",
                params![account.name, before.account.name],
            )?;
        }
    }
    record(
        db,
        actor,
        AuditAction::ModelAccountSaved,
        &id,
        json!({ "before": before_shape, "after": after }),
    )?;
    Ok(())
}

fn set_secret(
    db: &Connection,
    keyring: &Keyring,
    actor: (&str, &str),
    key: &str,
    secret: &str,
) -> Result<(), Refusal> {
    let account = find(db, key)?;
    let secret = secret.trim();
    if secret.is_empty() {
        return Err(Refusal::Invalid(format!(
            "the secret for `{}` is empty",
            account.account.name
        )));
    }
    let sealed = keyring.seal(&account.id, secret)?;
    db.execute(
        "UPDATE model_accounts SET secret = ?1, secret_tail = ?2, rotated_at = ?3 WHERE id = ?4",
        params![sealed, tail(secret), now_ms(), account.id],
    )?;
    record(
        db,
        actor,
        AuditAction::ModelAccountRotated,
        &account.id,
        json!({ "name": account.account.name, "first": !account.has_secret }),
    )?;
    Ok(())
}

fn set_status(
    db: &Connection,
    actor: (&str, &str),
    key: &str,
    status: AccountStatus,
) -> Result<(), Refusal> {
    if status == AccountStatus::Unknown {
        return Err(Refusal::Invalid(
            "a Model Account's status is `on` or `off`".into(),
        ));
    }
    let account = find(db, key)?;
    if account.status == status {
        return Ok(());
    }
    db.execute(
        "UPDATE model_accounts SET status = ?1 WHERE id = ?2",
        params![status.as_str(), account.id],
    )?;
    record(
        db,
        actor,
        AuditAction::ModelAccountSaved,
        &account.id,
        json!({
            "before": { "name": account.account.name, "status": account.status },
            "after": { "name": account.account.name, "status": status },
        }),
    )?;
    Ok(())
}

fn delete_account(db: &Connection, actor: (&str, &str), key: &str) -> Result<(), Refusal> {
    let account = find(db, key)?;
    let name = &account.account.name;
    if let Some(policy) = policies(db)?
        .into_iter()
        .find(|p| p.default_account.as_deref() == Some(name.as_str()))
    {
        return Err(Refusal::Conflict(format!(
            "`{name}` is the default account of `{}`: change that policy first",
            policy.scope
        )));
    }
    db.execute("DELETE FROM model_accounts WHERE id = ?1", [&account.id])?;
    record(
        db,
        actor,
        AuditAction::ModelAccountRemoved,
        &account.id,
        json!({ "before": shape(&account.account, &account.base_url), "after": null }),
    )?;
    Ok(())
}

fn check_name(name: &str) -> Result<(), Refusal> {
    if name.eq_ignore_ascii_case(PERSONAL) {
        return Err(Refusal::Invalid(
            "`personal` names each member's own sign-in: give the Model Account another name"
                .into(),
        ));
    }
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        return Err(Refusal::Invalid(
            "a Model Account name is lowercase letters, digits, `-` and `_`".into(),
        ));
    }
    Ok(())
}

fn check_url(url: &str) -> Result<(), Refusal> {
    match url::Url::parse(url) {
        Ok(parsed) if matches!(parsed.scheme(), "http" | "https") => Ok(()),
        _ => Err(Refusal::Invalid(format!(
            "the gateway URL `{url}` is not an http or https URL"
        ))),
    }
}

fn shape(account: &ModelAccount, base_url: &Option<String>) -> Value {
    json!({
        "name": account.name,
        "kind": account.kind,
        "api": account.api,
        "base_url": base_url,
        "models": account.models,
        "workspaces": account.workspaces,
        "rates": account.rates,
    })
}

fn json_text<T: Serialize>(value: &T) -> Result<String, Refusal> {
    Ok(serde_json::to_string(value).map_err(anyhow::Error::from)?)
}

fn policy_of(db: &Connection, scope: &PolicyScope) -> Result<Option<AccessPolicy>, Refusal> {
    Ok(policies(db)?.into_iter().find(|p| &p.scope == scope))
}

fn find(db: &Connection, key: &str) -> Result<AccountView, Refusal> {
    accounts(db)?
        .into_iter()
        .find(|a| a.id == key || a.account.name == key)
        .ok_or_else(|| Refusal::NotFound(format!("no Model Account `{key}`")))
}

fn find_by_id(db: &Connection, id: &str) -> Result<AccountView, Refusal> {
    accounts(db)?
        .into_iter()
        .find(|a| a.id == id)
        .ok_or_else(|| Refusal::NotFound(format!("no Model Account `{id}`")))
}
