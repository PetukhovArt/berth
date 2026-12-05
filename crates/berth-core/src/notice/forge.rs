use super::{Fact, Observed};

pub const REVIEW_REQUESTED: &str = "reviewRequested";
pub const REVIEW_QUEUED: &str = "reviewQueued";
pub const OWN_MR_DISCUSSION: &str = "ownMrDiscussion";
pub const OWN_MR_CHANGES_REQUESTED: &str = "ownMrChangesRequested";
pub const KINDS: [&str; 4] = [
    REVIEW_REQUESTED,
    REVIEW_QUEUED,
    OWN_MR_DISCUSSION,
    OWN_MR_CHANGES_REQUESTED,
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InboxFacts {
    pub connector: String,
    pub project: String,
    pub number: u64,
    pub draft: bool,
    pub author: bool,
    pub reviewer: bool,
    pub assignee: bool,
    pub unresolved_threads: Option<u32>,
    pub changes_requested: bool,
}

pub fn object(connector: &str, project: &str, number: u64) -> String {
    format!("mr:{connector}/{project}/{number}")
}

pub fn observed(items: &[InboxFacts]) -> Vec<Observed> {
    items
        .iter()
        .filter_map(|item| {
            let mut facts = Vec::new();
            if item.author {
                if item.changes_requested {
                    facts.push(Fact::Held {
                        signal: OWN_MR_CHANGES_REQUESTED.into(),
                    });
                }
                if let Some(count) = item.unresolved_threads {
                    facts.push(Fact::Messages {
                        signal: OWN_MR_DISCUSSION.into(),
                        count: count.into(),
                    });
                }
            } else if item.reviewer {
                facts.push(Fact::Held {
                    signal: REVIEW_REQUESTED.into(),
                });
            } else if item.assignee {
                facts.push(Fact::Held {
                    signal: REVIEW_QUEUED.into(),
                });
            }
            (!facts.is_empty()).then(|| Observed {
                object: object(&item.connector, &item.project, item.number),
                draft: item.draft,
                facts,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(number: u64) -> InboxFacts {
        InboxFacts {
            connector: "gitlab".into(),
            project: "g/p".into(),
            number,
            ..InboxFacts::default()
        }
    }

    fn signals(observed: &Observed) -> Vec<&str> {
        observed
            .facts
            .iter()
            .map(|fact| match fact {
                Fact::Held { signal } | Fact::Messages { signal, .. } => signal.as_str(),
            })
            .collect()
    }

    #[test]
    fn a_review_request_is_a_held_signal_keyed_by_the_merge_request() {
        let observed = observed(&[InboxFacts {
            reviewer: true,
            assignee: true,
            ..item(7)
        }]);
        assert_eq!(observed.len(), 1);
        assert_eq!(observed[0].object, "mr:gitlab/g/p/7");
        assert_eq!(
            observed[0].facts,
            [Fact::Held {
                signal: REVIEW_REQUESTED.into()
            }]
        );
    }

    #[test]
    fn a_merge_request_assigned_to_you_enters_your_queue() {
        let observed = observed(&[InboxFacts {
            assignee: true,
            ..item(8)
        }]);
        assert_eq!(signals(&observed[0]), [REVIEW_QUEUED]);
    }

    #[test]
    fn your_own_merge_request_counts_its_unresolved_threads() {
        let observed = observed(&[
            InboxFacts {
                author: true,
                reviewer: true,
                unresolved_threads: Some(3),
                ..item(9)
            },
            InboxFacts {
                author: true,
                unresolved_threads: None,
                ..item(10)
            },
        ]);
        assert_eq!(observed.len(), 1);
        assert_eq!(
            observed[0].facts,
            [Fact::Messages {
                signal: OWN_MR_DISCUSSION.into(),
                count: 3
            }]
        );
    }

    #[test]
    fn the_draft_flag_passes_to_the_gate() {
        let observed = observed(&[InboxFacts {
            reviewer: true,
            draft: true,
            ..item(11)
        }]);
        assert!(observed[0].draft);
    }

    #[test]
    fn a_review_request_held_three_minutes_raises_one_notice() {
        let mut gate = super::super::Gate::default();
        gate.poll(0, Some(&[]));
        let request = observed(&[InboxFacts {
            reviewer: true,
            ..item(12)
        }]);
        assert!(gate.poll(0, Some(&request)).is_empty());
        let raised = gate.poll(super::super::HOLD_MS, Some(&request));
        assert_eq!(raised.len(), 1);
        assert_eq!(raised[0].object, "mr:gitlab/g/p/12");
    }
}
