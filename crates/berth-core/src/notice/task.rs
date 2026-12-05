use super::{Fact, Observed};

pub const TASK_ASSIGNED: &str = "taskAssigned";
pub const TASK_STATUS: &str = "taskStatus";
pub const TASK_MENTION: &str = "taskMention";
pub const KINDS: [&str; 3] = [TASK_ASSIGNED, TASK_STATUS, TASK_MENTION];

pub fn object(connector: &str, key: &str) -> String {
    format!("jira:{connector}/{key}")
}

pub fn assigned(object: String, status: &str) -> Observed {
    Observed {
        object,
        draft: false,
        facts: vec![
            Fact::Held {
                signal: TASK_ASSIGNED.into(),
            },
            Fact::Held {
                signal: format!("{TASK_STATUS}:{status}"),
            },
        ],
    }
}

pub fn mentioned(object: String, count: u64) -> Observed {
    Observed {
        object,
        draft: false,
        facts: vec![Fact::Messages {
            signal: TASK_MENTION.into(),
            count,
        }],
    }
}
