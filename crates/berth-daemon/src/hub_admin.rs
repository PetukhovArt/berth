use anyhow::Result;
use berth_core::ServerEvent;
use berth_hub::{AdminChange, AdminView, Incompatible, Me, Permission};
use serde::Serialize;

use crate::channels::hub;
use crate::config::Config;
use crate::embedded_hub;

#[derive(Debug, Serialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub(crate) enum HubView {
    Local,
    Legacy,
    Incompatible(Incompatible),
    Pending {
        member: String,
    },
    Joined {
        me: Me,
        admin: Option<Box<AdminView>>,
    },
}

pub(crate) async fn view() -> Result<HubView> {
    let Some(team) = embedded_hub::team(&Config::load()) else {
        embedded_hub::client()?;
        return Ok(HubView::Local);
    };
    let hub = hub()?;
    let me = match hub.me().await {
        Ok(me) => me,
        Err(e) => {
            if let Some(refusal) = e.downcast_ref::<Incompatible>() {
                return Ok(HubView::Incompatible(refusal.clone()));
            }
            return crate::hub_session::pending_on(&team.url)
                .map(|member| HubView::Pending { member })
                .ok_or(e);
        }
    };
    if me.role.is_none() {
        return Ok(HubView::Legacy);
    }
    let admin = if me.holds(Permission::AdminManage) {
        Some(Box::new(hub.admin_view().await?))
    } else {
        None
    };
    Ok(HubView::Joined { me, admin })
}

pub(crate) async fn change(json: &str) -> Result<HubView> {
    let change: AdminChange = serde_json::from_str(json)?;
    hub()?.admin_change(&change).await?;
    view().await
}

pub(crate) fn reply(req_id: u64, result: Result<HubView>) -> ServerEvent {
    match result.and_then(|view| Ok(serde_json::to_string(&view)?)) {
        Ok(json) => ServerEvent::Hub { req_id, json },
        Err(e) => ServerEvent::Error {
            req_id: Some(req_id),
            message: format!("{e:#}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use berth_hub::{Peer, RoleRef, Update};
    use serde_json::json;

    #[test]
    fn the_view_is_tagged_by_state_as_the_app_reads_it() {
        assert_eq!(
            serde_json::to_value(HubView::Local).unwrap(),
            json!({ "state": "local" })
        );
        assert_eq!(
            serde_json::to_value(HubView::Legacy).unwrap(),
            json!({ "state": "legacy" })
        );
        let refusal = Incompatible {
            ours: Peer {
                protocol: 2,
                version: "0.30.0".into(),
            },
            hub: Peer {
                protocol: 1,
                version: "0.28.0".into(),
            },
            update: Update::Hub,
        };
        assert_eq!(
            serde_json::to_value(HubView::Incompatible(refusal)).unwrap(),
            json!({
                "state": "incompatible",
                "ours": { "protocol": 2, "version": "0.30.0" },
                "hub": { "protocol": 1, "version": "0.28.0" },
                "update": "hub",
            })
        );
        let me = Me {
            id: "m-1".into(),
            name: "ann".into(),
            role: Some(RoleRef {
                id: "guest".into(),
                name: "Guest".into(),
            }),
            permissions: vec!["channels.read".into()],
        };
        assert_eq!(
            serde_json::to_value(HubView::Joined { me, admin: None }).unwrap(),
            json!({
                "state": "joined",
                "me": { "id": "m-1", "name": "ann", "role": { "id": "guest", "name": "Guest" }, "permissions": ["channels.read"] },
                "admin": null,
            })
        );
    }
}
