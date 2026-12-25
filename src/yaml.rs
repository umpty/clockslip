//! YAML documents as a tree that knows the line of each value.

use std::collections::HashMap;
use std::rc::Rc;

use granit_parser::{Event, Parser};

/// A document that is nested deeper is refused.
const DEEPEST: usize = 100;

/// How many maps are merged into one. A file can merge maps that merge others,
/// and so unfold into more than anyone can read.
const MOST_MERGED: usize = 100;

#[derive(Debug, Clone)]
pub struct Node {
    pub line: usize,
    pub value: Value,
}

#[derive(Debug, Clone)]
pub enum Value {
    Text(String),
    List(Vec<Rc<Node>>),
    Map(Vec<(Rc<Node>, Rc<Node>)>),
}

impl Node {
    pub fn text(&self) -> Option<&str> {
        match &self.value {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn list(&self) -> Option<&[Rc<Self>]> {
        match &self.value {
            Value::List(items) => Some(items),
            _ => None,
        }
    }

    pub fn entries(&self) -> &[(Rc<Self>, Rc<Self>)] {
        match &self.value {
            Value::Map(entries) => entries,
            _ => &[],
        }
    }

    /// The value of a key, also of one that `<<` merges in.
    pub fn get(&self, key: &str) -> Option<&Rc<Self>> {
        let mut left = MOST_MERGED;
        self.find(key, &mut left)
    }

    fn find(&self, key: &str, left: &mut usize) -> Option<&Rc<Self>> {
        let entries = self.entries();
        let own = |key: &str| {
            let mut found = entries.iter().filter(|(name, _)| name.text() == Some(key));
            found.next().map(|(_, value)| value)
        };
        own(key).or_else(|| {
            let merged = own("<<")?;
            let maps = merged.list().unwrap_or(std::slice::from_ref(merged));
            maps.iter().find_map(|map| {
                *left = left.checked_sub(1)?;
                map.find(key, left)
            })
        })
    }
}

/// Why a file is not YAML.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("line {line}: {reason}")]
pub struct Broken {
    pub line: usize,
    pub reason: String,
}

/// A list or map that is not closed yet.
struct Open {
    line: usize,
    anchor: usize,
    map: bool,
    nodes: Vec<Rc<Node>>,
}

impl Open {
    fn close(self) -> Node {
        let value = if self.map {
            let mut nodes = self.nodes.into_iter();
            let pair = || Some((nodes.next()?, nodes.next()?));
            Value::Map(std::iter::from_fn(pair).collect())
        } else {
            Value::List(self.nodes)
        };
        Node {
            line: self.line,
            value,
        }
    }
}

/// Reads all documents of a file.
pub fn read(content: &str) -> Result<Vec<Rc<Node>>, Broken> {
    let mut documents = Vec::new();
    let mut open: Vec<Open> = Vec::new();
    let mut anchors = HashMap::new();
    for event in Parser::new_from_str(content) {
        let (event, span) = event.map_err(|error| Broken {
            line: error.marker().line(),
            reason: error.info().clone(),
        })?;
        let line = span.start.line();
        let (anchor, node) = match event {
            Event::Scalar {
                value: text,
                anchor_id: anchor,
                ..
            } => {
                let value = Value::Text(text.into_owned());
                (anchor, Rc::new(Node { line, value }))
            }
            Event::Alias {
                anchor_id: anchor, ..
            } => {
                let nothing = || {
                    Rc::new(Node {
                        line,
                        value: Value::Text(String::new()),
                    })
                };
                let node = anchors.get(&anchor).map_or_else(nothing, Rc::clone);
                (0, node)
            }
            Event::SequenceStart {
                anchor_id: anchor, ..
            }
            | Event::MappingStart {
                anchor_id: anchor, ..
            } => {
                if open.len() == DEEPEST {
                    let reason = format!("it is nested more than {DEEPEST} levels deep");
                    return Err(Broken { line, reason });
                }
                open.push(Open {
                    line,
                    anchor,
                    map: matches!(event, Event::MappingStart { .. }),
                    nodes: Vec::new(),
                });
                continue;
            }
            Event::SequenceEnd { .. } | Event::MappingEnd { .. } => {
                let Some(closed) = open.pop() else { continue };
                (closed.anchor, Rc::new(closed.close()))
            }
            _ => continue,
        };
        if anchor > 0 {
            anchors.insert(anchor, Rc::clone(&node));
        }
        match open.last_mut() {
            Some(parent) => parent.nodes.push(node),
            None => documents.push(node),
        }
    }
    Ok(documents)
}
