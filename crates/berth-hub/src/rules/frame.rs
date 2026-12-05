use std::ops::{Deref, DerefMut};

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::canvas::RunView;
use crate::rights::{Member, Permission};
use crate::server::Shared;
use crate::store::{Event, Store};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "frame", rename_all = "snake_case")]
pub enum RuleFrame {
    RuleDispatch,
    RuleRun {
        rule: String,
        run: RunView,
    },
    RuleChanged {
        rule: String,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone)]
pub(crate) struct Sent {
    pub(crate) frame: RuleFrame,
    owner: String,
    team: bool,
}

impl Sent {
    pub(crate) fn reaches(&self, reader: &Member) -> bool {
        self.owner == reader.id || (self.team && reader.holds(Permission::RulesRead))
    }
}

fn of_team(scope: &str) -> bool {
    scope.starts_with("workspace:")
}

#[derive(Default)]
pub(crate) struct Out {
    events: Vec<Event>,
    frames: Vec<Sent>,
}

impl Deref for Out {
    type Target = Vec<Event>;

    fn deref(&self) -> &Vec<Event> {
        &self.events
    }
}

impl DerefMut for Out {
    fn deref_mut(&mut self) -> &mut Vec<Event> {
        &mut self.events
    }
}

impl Out {
    pub(super) fn mark(&self) -> (usize, usize) {
        (self.events.len(), self.frames.len())
    }

    pub(super) fn rewind(&mut self, (events, frames): (usize, usize)) {
        self.events.truncate(events);
        self.frames.truncate(frames);
    }

    pub(super) fn dispatch(&mut self, owner: &str) {
        self.frames.push(Sent {
            frame: RuleFrame::RuleDispatch,
            owner: owner.to_owned(),
            team: false,
        });
    }

    pub(super) fn run(&mut self, store: &Store, run: &str) -> Result<()> {
        let found: Option<(String, String, String)> = store
            .db
            .query_row(
                "SELECT r.rule, r.owner, ru.scope FROM rule_runs r JOIN rules ru ON ru.id = r.rule
                 WHERE r.id = ?1",
                [run],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((rule, owner, scope)) = found else {
            return Ok(());
        };
        let Some(view) = store.run_view(run)? else {
            return Ok(());
        };
        self.frames.push(Sent {
            frame: RuleFrame::RuleRun { rule, run: view },
            owner,
            team: of_team(&scope),
        });
        Ok(())
    }

    pub(super) fn changed(&mut self, db: &Connection, rule: &str) -> Result<()> {
        let found: Option<(String, String)> = db
            .query_row(
                "SELECT owner, scope FROM rules WHERE id = ?1",
                [rule],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((owner, scope)) = found {
            self.frames.push(Sent {
                frame: RuleFrame::RuleChanged {
                    rule: rule.to_owned(),
                },
                owner,
                team: of_team(&scope),
            });
        }
        Ok(())
    }
}

pub(crate) fn announce(s: &Shared, out: Out) {
    for event in out.events {
        let _ = s.appended.send(event);
    }
    let team_rule_changed = out
        .frames
        .iter()
        .any(|sent| sent.team && matches!(sent.frame, RuleFrame::RuleChanged { .. }));
    if team_rule_changed {
        s.hub_store.rules_mirror.owe();
    }
    for sent in out.frames {
        let _ = s.rule_frames.send(sent);
    }
}
