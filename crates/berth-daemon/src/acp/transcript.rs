use super::map::{apply_patch, TextKind, ToolPatch, Update};
use berth_core::acp::{AcpItem, AcpItemAt, AcpTool};
use std::collections::HashMap;
use std::time::{Duration, Instant as ReadAt};
use tokio::time::Instant;

const TEXT_EMIT_GAP: Duration = Duration::from_millis(50);

struct OpenText {
    seq: u64,
    kind: TextKind,
    text: String,
    emitted_at: Instant,
    unsent: bool,
}

pub struct Transcript {
    last_seq: u64,
    open: Option<OpenText>,
    tools: HashMap<String, (u64, AcpTool)>,
    read_at: Option<ReadAt>,
}

impl Transcript {
    pub fn after(last_seq: u64) -> Self {
        Self {
            last_seq,
            open: None,
            tools: HashMap::new(),
            read_at: None,
        }
    }

    pub fn push(&mut self, item: AcpItem) -> Vec<AcpItemAt> {
        let mut out = self.flush();
        if !matches!(
            self.open.as_ref().map(|text| &text.kind),
            Some(TextKind::Assistant(Some(_)))
        ) {
            self.open = None;
        }
        out.push(AcpItemAt {
            seq: self.next_seq(),
            item,
        });
        out
    }

    pub fn apply(&mut self, update: Update, now: Instant, read_at: ReadAt) -> Vec<AcpItemAt> {
        self.read_at.get_or_insert(read_at);
        match update {
            Update::Text(kind, chunk) => self.text(kind, chunk, now),
            Update::Tool(patch) => self.tool(patch),
            Update::Plan(entries) => self.push(AcpItem::Plan { entries }),
            Update::Title(_) | Update::Ignored => Vec::new(),
        }
    }

    pub fn completed_tool(&self, id: &str) -> Option<&AcpTool> {
        self.tools
            .get(id)
            .map(|(_, tool)| tool)
            .filter(|tool| tool.status == "completed")
    }

    pub fn flush_due(&self) -> Option<Instant> {
        self.open
            .as_ref()
            .filter(|open| open.unsent)
            .map(|open| open.emitted_at + TEXT_EMIT_GAP)
    }

    pub fn stamp(&mut self, emitted: &[AcpItemAt]) -> Option<ReadAt> {
        if emitted.is_empty() {
            return None;
        }
        self.read_at.take()
    }

    pub fn flush(&mut self) -> Vec<AcpItemAt> {
        match &mut self.open {
            Some(open) if open.unsent => {
                open.unsent = false;
                open.emitted_at = Instant::now();
                vec![open_item(open)]
            }
            _ => Vec::new(),
        }
    }

    fn text(&mut self, kind: TextKind, chunk: String, now: Instant) -> Vec<AcpItemAt> {
        if let Some(open) = self.open.as_mut().filter(|o| o.kind == kind) {
            open.text.push_str(&chunk);
            if now.duration_since(open.emitted_at) < TEXT_EMIT_GAP {
                open.unsent = true;
                return Vec::new();
            }
            open.emitted_at = now;
            open.unsent = false;
            return vec![open_item(open)];
        }
        let mut out = self.flush();
        let open = OpenText {
            seq: self.next_seq(),
            kind,
            text: chunk,
            emitted_at: now,
            unsent: false,
        };
        out.push(open_item(&open));
        self.open = Some(open);
        out
    }

    fn tool(&mut self, patch: ToolPatch) -> Vec<AcpItemAt> {
        if self.tools.contains_key(&patch.id) {
            let mut out = self.flush();
            let (seq, tool) = self.tools.get_mut(&patch.id).expect("checked above");
            apply_patch(tool, patch);
            out.push(AcpItemAt {
                seq: *seq,
                item: AcpItem::Tool(tool.clone()),
            });
            return out;
        }
        let mut tool = AcpTool {
            id: patch.id.clone(),
            status: "pending".into(),
            kind: "other".into(),
            ..Default::default()
        };
        apply_patch(&mut tool, patch);
        let out = self.push(AcpItem::Tool(tool.clone()));
        if let Some(last) = out.last() {
            self.tools.insert(tool.id.clone(), (last.seq, tool));
        }
        out
    }

    fn next_seq(&mut self) -> u64 {
        self.last_seq += 1;
        self.last_seq
    }
}

fn open_item(open: &OpenText) -> AcpItemAt {
    let text = open.text.clone();
    AcpItemAt {
        seq: open.seq,
        item: match open.kind {
            TextKind::User => AcpItem::User {
                text,
                attachments: Vec::new(),
                rewind: None,
            },
            TextKind::Assistant(_) => AcpItem::Assistant { text },
            TextKind::Thought => AcpItem::Thought { text },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(text: &str) -> Update {
        Update::Text(TextKind::Assistant(None), text.into())
    }

    #[test]
    fn identified_answer_keeps_its_place_across_notices_tools_and_steering() {
        let delta = |id: &str, text: &str| {
            super::super::map::session_update(&serde_json::json!({"update": {
                "sessionUpdate": "agent_message_chunk", "messageId": id,
                "content": {"type": "text", "text": text}
            }}))
        };
        let mut t = Transcript::after(0);
        let now = Instant::now();
        let mut rows = std::collections::BTreeMap::new();
        let mut save = |changes: Vec<AcpItemAt>| {
            rows.extend(changes.into_iter().map(|row| (row.seq, row.item)));
        };
        save(t.apply(delta("a", "сочет"), now, ReadAt::now()));
        save(t.push(AcpItem::Notice {
            text: "Renamed".into(),
            diagnostic: None,
        }));
        save(t.apply(
            Update::Tool(ToolPatch {
                id: "cmd".into(),
                ..Default::default()
            }),
            now,
            ReadAt::now(),
        ));
        save(t.push(AcpItem::User {
            text: "more".into(),
            attachments: Vec::new(),
            rewind: None,
        }));
        save(t.apply(delta("a", "ание"), now, ReadAt::now()));
        save(t.apply(delta("b", "next"), now, ReadAt::now()));
        save(t.flush());
        assert_eq!(
            rows[&1],
            AcpItem::Assistant {
                text: "сочетание".into()
            }
        );
        assert!(matches!(rows[&2], AcpItem::Notice { .. }));
        assert!(matches!(rows[&3], AcpItem::Tool(_)));
        assert!(matches!(rows[&4], AcpItem::User { .. }));
        assert_eq!(
            rows[&5],
            AcpItem::Assistant {
                text: "next".into()
            }
        );
    }

    #[test]
    fn chunks_coalesce_into_one_item_and_the_tail_flushes() {
        let mut t = Transcript::after(10);
        let now = Instant::now();
        let first = t.apply(chunk("Hel"), now, ReadAt::now());
        assert_eq!(first[0].seq, 11);
        assert!(t.apply(chunk("lo"), now, ReadAt::now()).is_empty());
        let tail = t.flush();
        assert_eq!(
            tail,
            vec![AcpItemAt {
                seq: 11,
                item: AcpItem::Assistant {
                    text: "Hello".into()
                }
            }]
        );
        assert!(t.flush().is_empty());
    }

    #[test]
    fn a_tool_closes_the_text_run_and_its_update_keeps_the_seq() {
        let mut t = Transcript::after(0);
        let now = Instant::now();
        t.apply(chunk("a"), now, ReadAt::now());
        t.apply(chunk("b"), now, ReadAt::now());
        let call = t.apply(
            Update::Tool(ToolPatch {
                id: "t".into(),
                title: Some("Run".into()),
                ..Default::default()
            }),
            now,
            ReadAt::now(),
        );
        assert_eq!(call.len(), 2);
        assert_eq!(call[1].seq, 2);
        let update = t.apply(
            Update::Tool(ToolPatch {
                id: "t".into(),
                status: Some("completed".into()),
                ..Default::default()
            }),
            now,
            ReadAt::now(),
        );
        let AcpItem::Tool(tool) = &update[0].item else {
            panic!("not a tool")
        };
        assert_eq!((update[0].seq, tool.status.as_str()), (2, "completed"));
        assert_eq!(t.apply(chunk("c"), now, ReadAt::now())[0].seq, 3);
    }
}
