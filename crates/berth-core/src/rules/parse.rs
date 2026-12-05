use std::fmt;

use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::Serialize;
use serde_saphyr::Spanned;

use super::ast::Rule;
use super::validate::{validate, Problem, Seg};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    pub line: u64,
    pub column: u64,
    pub path: String,
    pub message: String,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line > 0 {
            write!(f, "{}:{}: ", self.line, self.column)?;
        }
        f.write_str(&self.message)?;
        if !self.path.is_empty() {
            write!(f, " (at {})", self.path)?;
        }
        Ok(())
    }
}

pub fn parse_rule(text: &str) -> Result<Rule, Vec<Diagnostic>> {
    let rule: Rule = serde_saphyr::from_str(text).map_err(|e| vec![yaml_diagnostic(&e)])?;
    let problems = validate(&rule);
    if problems.is_empty() {
        return Ok(rule);
    }
    let tree = serde_saphyr::from_str::<Spanned<Node>>(text).ok();
    Err(problems
        .into_iter()
        .map(|problem| locate(tree.as_ref(), problem))
        .collect())
}

pub fn to_yaml(rule: &Rule) -> String {
    serde_saphyr::to_string(rule).unwrap_or_default()
}

pub(crate) fn yaml_diagnostic(error: &serde_saphyr::Error) -> Diagnostic {
    let (line, column) = error
        .location()
        .map(|at| (at.line(), at.column()))
        .unwrap_or((0, 0));
    let text = error.without_snippet().to_string();
    let message = text
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .trim_end_matches(&format!(" at line {line}, column {column}"))
        .to_owned();
    Diagnostic {
        line,
        column,
        path: String::new(),
        message,
    }
}

pub(crate) fn locate(tree: Option<&Spanned<Node>>, problem: Problem) -> Diagnostic {
    let path = problem.path_text();
    let (mut line, mut column) = (0, 0);
    let mut segs = problem.path.iter();
    let mut node = tree;
    while let Some(at) = node {
        line = at.referenced.line();
        column = at.referenced.column();
        node = segs.next().and_then(|seg| at.value.child(seg));
    }
    Diagnostic {
        line,
        column,
        path,
        message: problem.message,
    }
}

#[derive(Debug)]
pub(crate) enum Node {
    Map(Vec<(String, Spanned<Node>)>),
    Seq(Vec<Spanned<Node>>),
    Leaf,
}

impl Node {
    fn child(&self, seg: &Seg) -> Option<&Spanned<Node>> {
        match (self, seg) {
            (Node::Map(entries), Seg::Key(key)) => entries
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, child)| child),
            (Node::Seq(items), Seg::Index(index)) => items.get(*index),
            _ => None,
        }
    }
}

impl<'de> Deserialize<'de> for Node {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(NodeVisitor)
    }
}

struct NodeVisitor;

impl<'de> Visitor<'de> for NodeVisitor {
    type Value = Node;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any YAML node")
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> Result<Node, E> {
        Ok(Node::Leaf)
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> Result<Node, E> {
        Ok(Node::Leaf)
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> Result<Node, E> {
        Ok(Node::Leaf)
    }
    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Node, E> {
        Ok(Node::Leaf)
    }
    fn visit_str<E: de::Error>(self, _: &str) -> Result<Node, E> {
        Ok(Node::Leaf)
    }
    fn visit_unit<E: de::Error>(self) -> Result<Node, E> {
        Ok(Node::Leaf)
    }
    fn visit_none<E: de::Error>(self) -> Result<Node, E> {
        Ok(Node::Leaf)
    }
    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Node, D::Error> {
        Node::deserialize(d)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Node, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element::<Spanned<Node>>()? {
            items.push(item);
        }
        Ok(Node::Seq(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Node, A::Error> {
        let mut entries = Vec::new();
        while let Some(key) = map.next_key::<serde_json::Value>()? {
            let key = match key {
                serde_json::Value::String(text) => text,
                other => other.to_string(),
            };
            entries.push((key, map.next_value::<Spanned<Node>>()?));
        }
        Ok(Node::Map(entries))
    }
}
