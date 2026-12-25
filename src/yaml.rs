//! YAML documents as a tree that knows the line of each value.

use std::collections::HashMap;
use std::rc::Rc;

use granit_parser::{Event, Parser, ScalarStyle};

/// A document that is nested deeper is refused.
const DEEPEST: usize = 100;

/// How many entries the aliases of a file can stand for. They can point to maps
/// that merge others, and so unfold into more than anyone can read.
const MOST_REPEATED: usize = 1_000_000;

#[derive(Debug, Clone)]
pub struct Node {
    pub line: usize,
    /// Whether the value is written without quotes, and so can be a number.
    pub plain: bool,
    /// How many entries there are to look through, with those of merged maps.
    size: usize,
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

    pub fn is_null(&self) -> bool {
        self.plain && matches!(self.text(), Some("" | "~" | "null" | "Null" | "NULL"))
    }

    /// Reads the words of YAML 1.1, as Kubernetes does.
    pub fn boolean(&self) -> Option<bool> {
        let text = self.text().filter(|_| self.plain)?;
        let is_one_of = |words: [&str; 4]| {
            let capital = |word: &str| word[..1].to_uppercase() + &word[1..];
            let mut words = words.into_iter();
            words.any(|word| [word, &capital(word), &word.to_uppercase()].contains(&text))
        };
        if is_one_of(["y", "yes", "true", "on"]) {
            Some(true)
        } else {
            is_one_of(["n", "no", "false", "off"]).then_some(false)
        }
    }

    /// Reads a whole number, also in other notations such as `1e2`.
    pub fn integer(&self) -> Option<i64> {
        let text = self.text().filter(|_| self.plain)?;
        let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
        if !digits.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
            return None;
        }
        if let Some(digits) = digits.strip_prefix("0x") {
            let value = i64::from_str_radix(digits, 16).ok()?;
            return Some(if text.starts_with('-') { -value } else { value });
        }
        let exact = text.replace('_', "").parse().ok();
        exact.or_else(|| {
            let value: f64 = text.parse().ok()?;
            let is_whole = value.fract() == 0.0 && value.abs() < 1e15;
            #[expect(clippy::cast_possible_truncation, reason = "it is whole and small")]
            is_whole.then_some(value as i64)
        })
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

    /// The value of a key, by the name that is written there.
    pub fn own(&self, key: &str) -> Option<&Rc<Self>> {
        let mut entries = self.entries().iter();
        let found = entries.find(|(name, _)| name.text() == Some(key));
        found.map(|(_, value)| value)
    }

    /// The value of a key as Kubernetes reads it. What comes later wins, also
    /// what `<<` merges in there.
    pub fn get(&self, key: &str) -> Option<&Rc<Self>> {
        let mut entries = self.entries().iter().rev();
        entries.find_map(|(name, value)| match name.text() {
            Some(name) if name == key => Some(value),
            Some("<<") => value.merged().iter().find_map(|map| map.get(key)),
            _ => None,
        })
    }

    /// The maps that `<<` with this value merges in.
    fn merged(self: &Rc<Self>) -> &[Rc<Self>] {
        self.list().unwrap_or(std::slice::from_ref(self))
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
        let mut size = self.nodes.len();
        let mut add = |node: &Node| size = size.saturating_add(node.size);
        let value = if self.map {
            let mut nodes = self.nodes.into_iter();
            let pair = || Some((nodes.next()?, nodes.next()?));
            let entries: Vec<_> = std::iter::from_fn(pair).collect();
            let merged = entries.iter().filter(|(name, _)| name.text() == Some("<<"));
            merged.for_each(|(_, value)| add(value));
            Value::Map(entries)
        } else {
            self.nodes.iter().for_each(|node| add(node));
            Value::List(self.nodes)
        };
        Node {
            line: self.line,
            plain: false,
            size,
            value,
        }
    }
}

/// Reads all documents of a file.
pub fn read(content: &str) -> Result<Vec<Rc<Node>>, Broken> {
    let mut documents = Vec::new();
    let mut open: Vec<Open> = Vec::new();
    let mut anchors = HashMap::new();
    let mut repeated = 0_usize;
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
                style,
                ..
            } => {
                let value = Value::Text(text.into_owned());
                let plain = matches!(style, ScalarStyle::Plain { .. });
                (
                    anchor,
                    Rc::new(Node {
                        line,
                        plain,
                        size: 1,
                        value,
                    }),
                )
            }
            Event::Alias {
                anchor_id: anchor, ..
            } => {
                let nothing = || {
                    Rc::new(Node {
                        line,
                        plain: true,
                        size: 1,
                        value: Value::Text(String::new()),
                    })
                };
                let node = anchors.get(&anchor).map_or_else(nothing, Rc::clone);
                repeated = node.size.saturating_add(repeated);
                if repeated > MOST_REPEATED {
                    let reason = "its aliases stand for more than a million entries".to_owned();
                    return Err(Broken { line, reason });
                }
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
