use anyhow::Result;
use berth_core::rules::decide::rule_version;
use berth_core::rules::{to_yaml, Rule};
use rusqlite::{params, OptionalExtension};
use serde_json::json;

use super::canvas::WaitingVersion;
use super::frame::Out;
use super::run::{schedule, RULES_CHANNEL};
use super::{view, Approval, Published, LIVE};
use crate::admin::{record, AuditAction};
use crate::rights::{Member, Permission};
use crate::store::{
    now_ms, random_token, Store, EVENT_TAG, KIND_ANSWER, KIND_REQUEST, KIND_SETTLED,
};

pub(super) const APPROVAL_TABLE: &str = "
    CREATE TABLE IF NOT EXISTS rule_approvals (
      rule TEXT NOT NULL, version TEXT NOT NULL, agent TEXT NOT NULL, channel TEXT NOT NULL,
      seq INTEGER NOT NULL, status TEXT NOT NULL, created_at INTEGER NOT NULL,
      PRIMARY KEY (rule, version));";

const PENDING: &str = "pending";
const DENIED: &str = "denied";
const SUPERSEDED: &str = "superseded";
const SUPERSEDED_TEXT: &str = "Closed: the rule's owner published a newer version";
const OPTIONS: [&str; 2] = ["Approve", "Reject"];

pub(crate) fn line_diff(old: &[&str], new: &[&str]) -> String {
    let (n, m) = (old.len(), new.len());
    let mut common = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            common[i][j] = if old[i] == new[j] {
                common[i + 1][j + 1] + 1
            } else {
                common[i + 1][j].max(common[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::with_capacity(n + m);
    while i < n || j < m {
        if i < n && j < m && old[i] == new[j] {
            out.push(format!("  {}", old[i]));
            i += 1;
            j += 1;
        } else if i < n && (j == m || common[i + 1][j] >= common[i][j + 1]) {
            out.push(format!("- {}", old[i]));
            i += 1;
        } else {
            out.push(format!("+ {}", new[j]));
            j += 1;
        }
    }
    out.join("\n")
}

fn yaml_diff(live: Option<&Rule>, wanted: &Rule) -> String {
    let before = live.map(to_yaml).unwrap_or_default();
    let after = to_yaml(wanted);
    let old: Vec<&str> = before.lines().collect();
    let new: Vec<&str> = after.lines().collect();
    line_diff(&old, &new)
}

fn verdict(answer: &str) -> Option<bool> {
    match answer.trim().to_lowercase().as_str() {
        "1" | "allow" | "approve" => Some(true),
        "2" | "deny" | "reject" => Some(false),
        _ => None,
    }
}

impl Store {
    pub(super) fn submit_rule(
        &self,
        by: &Member,
        agent: &str,
        rule: &Rule,
        out: &mut Out,
    ) -> Result<Published> {
        let mut published = None;
        self.atomic(out, |s, out| {
            published = Some(s.submit(by, agent, rule, out)?);
            Ok(())
        })?;
        Ok(published.expect("set by the committed transaction"))
    }

    fn submit(&self, by: &Member, agent: &str, rule: &Rule, out: &mut Out) -> Result<Published> {
        let scope = rule.scope.to_string();
        let version = rule_version(rule);
        let before: Option<(String, String, String)> = self
            .db
            .query_row(
                "SELECT id, version, status FROM rules WHERE owner = ?1 AND scope = ?2 AND name = ?3",
                params![by.id, scope, rule.name],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let unchanged = |id: &str, approval| -> Result<Published> {
            Ok(Published {
                rule: view(&self.db, id)?,
                changed: false,
                approval,
            })
        };
        if let Some((id, held, status)) = &before {
            if *held == version && status == LIVE {
                return unchanged(id, None);
            }
            if let Some(open) = self.open_approval(id, &version)? {
                return unchanged(id, Some(open));
            }
        }
        let now = now_ms();
        let id = match &before {
            Some((id, _, _)) => id.clone(),
            None => format!("rule-{}", &random_token()[..12]),
        };
        self.db.execute(
            "INSERT OR IGNORE INTO rule_versions (rule, version, v, ast, author, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                id,
                version,
                rule.v,
                serde_json::to_string(rule)?,
                agent,
                now
            ],
        )?;
        let live = match &before {
            None => {
                self.db.execute(
                    "INSERT INTO rules (id, owner, scope, name, status, version, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                    params![id, by.id, scope, rule.name, PENDING, version, now],
                )?;
                None
            }
            Some((_, _, status)) if status == PENDING || status == DENIED => {
                self.db.execute(
                    "UPDATE rules SET version = ?2, status = ?3, updated_at = ?4 WHERE id = ?1",
                    params![id, version, PENDING, now],
                )?;
                None
            }
            Some((_, held, _)) => {
                let ast: String = self.db.query_row(
                    "SELECT ast FROM rule_versions WHERE rule = ?1 AND version = ?2",
                    params![id, held],
                    |r| r.get(0),
                )?;
                Some(serde_json::from_str::<Rule>(&ast)?)
            }
        };
        let title = match live {
            Some(_) => format!("Publish the changed rule `{}`?", rule.name),
            None => format!("Publish the new rule `{}`?", rule.name),
        };
        let mut tags = vec![
            vec!["request".to_owned(), "approval".to_owned()],
            vec!["post".to_owned(), "approval".to_owned()],
            vec!["title".to_owned(), title.clone()],
            vec!["detail".to_owned(), yaml_diff(live.as_ref(), rule)],
        ];
        tags.extend(OPTIONS.map(|o| vec!["option".to_owned(), o.to_owned()]));
        let exists: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM channels WHERE key = ?1)",
            [RULES_CHANNEL],
            |r| r.get(0),
        )?;
        if !exists && by.holds(Permission::ChannelsCreate) {
            self.create_channel(RULES_CHANNEL, &by.id)?;
        }
        let event = self.post(RULES_CHANNEL, agent, KIND_REQUEST, &title, &tags)?;
        self.db.execute(
            "INSERT OR REPLACE INTO rule_approvals
             (rule, version, agent, channel, seq, status, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![id, version, agent, RULES_CHANNEL, event.seq, PENDING, now],
        )?;
        let approval = Approval {
            channel: RULES_CHANNEL.to_owned(),
            seq: event.seq,
            title,
            options: OPTIONS.map(String::from).to_vec(),
        };
        out.push(event);
        out.changed(&self.db, &id)?;
        Ok(Published {
            rule: view(&self.db, &id)?,
            changed: true,
            approval: Some(approval),
        })
    }

    fn open_approval(&self, rule: &str, version: &str) -> Result<Option<Approval>> {
        Ok(self
            .db
            .query_row(
                "SELECT a.channel, a.seq, e.content FROM rule_approvals a
                 JOIN events e ON e.channel = a.channel AND e.seq = a.seq
                 WHERE a.rule = ?1 AND a.version = ?2 AND a.status = ?3",
                params![rule, version, PENDING],
                |r| {
                    Ok(Approval {
                        channel: r.get(0)?,
                        seq: r.get(1)?,
                        title: r.get(2)?,
                        options: OPTIONS.map(String::from).to_vec(),
                    })
                },
            )
            .optional()?)
    }

    pub(super) fn waiting_version(&self, rule: &str) -> Result<Option<WaitingVersion>> {
        let found = self
            .db
            .query_row(
                "SELECT a.version, a.agent, a.channel, a.seq, e.content, e.tags, a.created_at
                 FROM rule_approvals a JOIN events e ON e.channel = a.channel AND e.seq = a.seq
                 WHERE a.rule = ?1 AND a.status = ?2 ORDER BY a.created_at DESC LIMIT 1",
                params![rule, PENDING],
                |r| {
                    Ok((
                        WaitingVersion {
                            version: r.get(0)?,
                            agent: r.get(1)?,
                            channel: r.get(2)?,
                            seq: r.get(3)?,
                            title: r.get(4)?,
                            diff: String::new(),
                            created_at: r.get(6)?,
                        },
                        r.get::<_, String>(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((mut waiting, tags)) = found else {
            return Ok(None);
        };
        let tags: Vec<Vec<String>> = serde_json::from_str(&tags).unwrap_or_default();
        if let Some(detail) = tags.into_iter().find(|t| t.len() == 2 && t[0] == "detail") {
            waiting.diff = detail[1].clone();
        }
        Ok(Some(waiting))
    }

    pub(crate) fn verdict_of(&self, owner: &str, channel: &str, seq: i64) -> Result<Option<bool>> {
        let needle = serde_json::to_string(&[EVENT_TAG, &seq.to_string()])?;
        let answers = self.rows(
            "SELECT content FROM events WHERE channel = ?1 AND seq > ?2 AND kind = ?3
             AND author = ?4 AND instr(tags, ?5) > 0 ORDER BY seq",
            params![channel, seq, KIND_ANSWER, owner, needle],
            |r| r.get::<_, String>(0),
        )?;
        Ok(answers.iter().find_map(|answer| verdict(answer)))
    }

    fn decide(&self, rule_id: &str, version: &str, owner: &str, allow: bool) -> Result<()> {
        let now = now_ms();
        let status = if allow { "approved" } else { DENIED };
        self.db.execute(
            "UPDATE rule_approvals SET status = ?3 WHERE rule = ?1 AND version = ?2",
            params![rule_id, version, status],
        )?;
        if !allow {
            self.db.execute(
                "UPDATE rules SET status = ?3, updated_at = ?4
                 WHERE id = ?1 AND version = ?2 AND status = ?5",
                params![rule_id, version, DENIED, now, PENDING],
            )?;
            return Ok(());
        }
        let ast: String = self.db.query_row(
            "SELECT ast FROM rule_versions WHERE rule = ?1 AND version = ?2",
            params![rule_id, version],
            |r| r.get(0),
        )?;
        let rule: Rule = serde_json::from_str(&ast)?;
        let (held, was): (String, String) = self.db.query_row(
            "SELECT version, status FROM rules WHERE id = ?1",
            [rule_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let had_live = was != PENDING && was != DENIED;
        self.db.execute(
            "UPDATE rules SET version = ?2, status = ?3, disabled_reason = NULL, disabled_by = NULL,
               updated_at = ?4
             WHERE id = ?1",
            params![rule_id, version, LIVE, now],
        )?;
        schedule(&self.db, rule_id, &rule, had_live)?;
        let name: String =
            self.db
                .query_row("SELECT name FROM members WHERE id = ?1", [owner], |r| {
                    r.get(0)
                })?;
        record(
            &self.db,
            (owner, &name),
            AuditAction::RuleApproved,
            rule_id,
            json!({
                "before": had_live.then(|| json!({ "version": held })),
                "after": { "name": rule.name, "scope": rule.scope.to_string(), "version": version },
            }),
        )?;
        Ok(())
    }

    pub(super) fn supersede_approvals(&self, rule: &str, out: &mut Out) -> Result<()> {
        let open = self.rows(
            "SELECT channel, seq, agent FROM rule_approvals WHERE rule = ?1 AND status = ?2",
            params![rule, PENDING],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )?;
        self.db.execute(
            "UPDATE rule_approvals SET status = ?3 WHERE rule = ?1 AND status = ?2",
            params![rule, PENDING, SUPERSEDED],
        )?;
        for (channel, seq, agent) in open {
            let tags = [vec![EVENT_TAG.to_owned(), seq.to_string()]];
            match self.post(&channel, &agent, KIND_SETTLED, SUPERSEDED_TEXT, &tags) {
                Ok(event) => out.push(event),
                Err(e) => {
                    tracing::warn!(rule = %rule, error = %e, "rules: closing a superseded approval failed")
                }
            }
        }
        Ok(())
    }

    pub(super) fn settle_approvals(&self, out: &mut Out) -> Result<()> {
        let open = self.rows(
            "SELECT a.rule, a.version, a.channel, a.seq, r.owner
             FROM rule_approvals a JOIN rules r ON r.id = a.rule WHERE a.status = ?1",
            [PENDING],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, String>(4)?,
                ))
            },
        )?;
        for (rule, version, channel, seq, owner) in open {
            let Some(allow) = self.verdict_of(&owner, &channel, seq)? else {
                continue;
            };
            let decided = self.atomic(out, |s, out| {
                s.decide(&rule, &version, &owner, allow)?;
                out.changed(&s.db, &rule)
            });
            if let Err(e) = decided {
                tracing::warn!(rule = %rule, error = %e, "rules: deciding an approval failed");
            }
        }
        Ok(())
    }
}
