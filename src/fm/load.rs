//! The frontmatter reader: split the `---` block, then parse it with yaml-rust2's event API.

use std::collections::HashMap;

use yaml_rust2::parser::{Event, MarkedEventReceiver, Parser};
use yaml_rust2::scanner::{Marker, TScalarStyle};

use crate::fm::value::{Meta, Ts, Value};
use crate::timefmt::parse_iso_lenient;

/// Split a document into its frontmatter block and its body.
///
/// Returns `(Some(yaml), body)` when the text opens with a `---` line and has a closing one;
/// `(None, body)` for foreign Markdown. The body is whitespace-trimmed on both ends, matching
/// `python-frontmatter`.
pub fn split_frontmatter(text: &str) -> (Option<String>, String) {
    let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = stripped.split_inclusive('\n');
    let Some(first) = lines.next() else {
        return (None, String::new());
    };
    if first.trim_end() != "---" {
        return (None, stripped.trim().to_string());
    }
    let mut yaml = String::new();
    for line in lines.by_ref() {
        let t = line.trim_end();
        if t == "---" || t == "..." {
            let body: String = lines.collect();
            return (Some(yaml), body.trim().to_string());
        }
        yaml.push_str(line);
    }
    // No closing delimiter: not frontmatter at all.
    (None, stripped.trim().to_string())
}

/// Parse a frontmatter YAML block into an ordered `Meta`. `None` on malformed YAML.
pub fn parse_meta(yaml: &str) -> Option<Meta> {
    if yaml.trim().is_empty() {
        return Some(Meta::new());
    }
    let mut sink = Loader::default();
    let mut parser = Parser::new_from_str(yaml);
    parser.load(&mut sink, false).ok()?;
    if sink.overflowed {
        return None;
    }
    match sink.docs.into_iter().next() {
        Some(Value::Map(m)) => Some(m),
        Some(Value::Null) | None => Some(Meta::new()),
        Some(_) => None,
    }
}

/// Resolve a plain scalar the way YAML 1.2 does, with a lenient timestamp pass on top.
///
/// The emitter's quoting rule reads this too: what resolves to a non-string here must be
/// written quoted, or the write does not round-trip.
pub(crate) fn resolve_plain(text: &str) -> Value {
    match text {
        "" | "~" | "null" | "Null" | "NULL" => return Value::Null,
        "true" | "True" | "TRUE" => return Value::Bool(true),
        "false" | "False" | "FALSE" => return Value::Bool(false),
        _ => {}
    }
    if let Ok(i) = text.parse::<i64>() {
        return Value::Int(i);
    }
    if let Some(hex) = text.strip_prefix("0x") {
        if let Ok(i) = i64::from_str_radix(hex, 16) {
            return Value::Int(i);
        }
    }
    if let Ok(f) = text.parse::<f64>() {
        if text.contains(['.', 'e', 'E']) {
            return Value::Float(f);
        }
    }
    if let Some(ts) = parse_iso_lenient(text) {
        return Value::Ts(Ts::new(text, ts));
    }
    Value::Str(text.to_string())
}

#[derive(Default)]
struct Loader {
    docs: Vec<Value>,
    stack: Vec<Node>,
    anchors: HashMap<usize, Value>,
    /// What anchors and aliases have copied so far, against [`MAX_COPIED`].
    copied: usize,
    /// The document asked for more than that and is unreadable.
    overflowed: bool,
}

/// The most values a document may copy through anchors and aliases. Without a bound, a few
/// hundred bytes of nested aliases expand to more than any machine holds.
const MAX_COPIED: usize = 10_000;

/// Count `value` and everything in it, stopping as soon as the budget is spent. Long text
/// counts for more, or one large scalar could be repeated without limit.
fn charge(copied: &mut usize, value: &Value) -> bool {
    *copied = copied.saturating_add(match value {
        Value::Str(s) => 1 + s.len() / 100,
        _ => 1,
    });
    if *copied > MAX_COPIED {
        return false;
    }
    match value {
        Value::List(items) => items.iter().all(|item| charge(copied, item)),
        Value::Map(entries) => entries.iter().all(|(key, item)| {
            *copied = copied.saturating_add(key.len() / 100);
            charge(copied, item)
        }),
        _ => true,
    }
}

enum Node {
    Seq(usize, Vec<Value>),
    /// (anchor, entries, pending key)
    Map(usize, Meta, Option<String>),
}

impl Loader {
    fn push(&mut self, value: Value, anchor: usize) {
        if anchor > 0 {
            // Nested anchors copy their contents once per level, so these count too.
            if charge(&mut self.copied, &value) {
                self.anchors.insert(anchor, value.clone());
            } else {
                self.overflowed = true;
            }
        }
        match self.stack.last_mut() {
            None => self.docs.push(value),
            Some(Node::Seq(_, items)) => items.push(value),
            Some(Node::Map(_, entries, pending)) => match pending.take() {
                None => {
                    let key = match &value {
                        Value::Str(s) => s.clone(),
                        Value::Ts(t) => t.raw.clone(),
                        Value::Int(i) => i.to_string(),
                        Value::Bool(b) => b.to_string(),
                        Value::Null => "null".to_string(),
                        _ => String::new(),
                    };
                    *pending = Some(key);
                }
                Some(key) => {
                    entries.insert(key, value);
                }
            },
        }
    }
}

impl MarkedEventReceiver for Loader {
    fn on_event(&mut self, ev: Event, _mark: Marker) {
        match ev {
            Event::Scalar(text, style, anchor, _tag) => {
                let value = match style {
                    TScalarStyle::Plain => resolve_plain(&text),
                    _ => Value::Str(text),
                };
                self.push(value, anchor);
            }
            Event::SequenceStart(anchor, _) => self.stack.push(Node::Seq(anchor, Vec::new())),
            Event::MappingStart(anchor, _) => self.stack.push(Node::Map(anchor, Meta::new(), None)),
            Event::SequenceEnd => {
                if let Some(Node::Seq(anchor, items)) = self.stack.pop() {
                    self.push(Value::List(items), anchor);
                }
            }
            Event::MappingEnd => {
                if let Some(Node::Map(anchor, entries, _)) = self.stack.pop() {
                    self.push(Value::Map(entries), anchor);
                }
            }
            Event::Alias(anchor) => {
                let value = match self.anchors.get(&anchor) {
                    Some(value) if charge(&mut self.copied, value) => value.clone(),
                    Some(_) => {
                        self.overflowed = true;
                        Value::Null
                    }
                    None => Value::Null,
                };
                self.push(value, 0);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests {
    use super::*;
    use crate::fm::value::TsValue;

    #[test]
    fn splits_a_shards_document() {
        let text = "---\nid: n-1\n---\n\nbody text\n";
        let (yaml, body) = split_frontmatter(text);
        assert_eq!(yaml.as_deref(), Some("id: n-1\n"));
        assert_eq!(body, "body text");
    }

    #[test]
    fn foreign_markdown_has_no_frontmatter() {
        let (yaml, body) = split_frontmatter("# Heading\n\ntext\n");
        assert!(yaml.is_none());
        assert_eq!(body, "# Heading\n\ntext");
    }

    #[test]
    fn unterminated_block_is_not_frontmatter() {
        let (yaml, body) = split_frontmatter("---\nid: n-1\nbody\n");
        assert!(yaml.is_none());
        assert!(body.starts_with("---"));
    }

    #[test]
    fn parses_python_written_scalars() {
        let meta = parse_meta(
            "created: 2026-09-05 07:27:02.307028+00:00\n\
             id: t-1S4Z\n\
             priority: null\n\
             blocked_by: []\n\
             tags:\n- x\n- y\n\
             quoted: '2026-01-02'\n\
             bare_date: 2026-01-02\n\
             naive: 2026-01-02T03:04:05\n\
             count: 12\n\
             flag: true\n\
             ratio: 1.5\n",
        )
        .unwrap();
        assert!(matches!(meta["created"], Value::Ts(_)));
        assert_eq!(meta["id"].as_str(), Some("t-1S4Z"));
        assert!(meta["priority"].is_null());
        assert_eq!(meta["blocked_by"].as_str_list(), Some(vec![]));
        assert_eq!(
            meta["tags"].as_str_list(),
            Some(vec!["x".into(), "y".into()])
        );
        assert_eq!(meta["quoted"].as_str(), Some("2026-01-02"));
        assert!(matches!(
            meta["bare_date"].as_ts().unwrap().value,
            TsValue::Date(_)
        ));
        assert!(matches!(
            meta["naive"].as_ts().unwrap().value,
            TsValue::Naive(_)
        ));
        assert_eq!(meta["count"].as_int(), Some(12));
        assert_eq!(meta["flag"], Value::Bool(true));
        assert!(matches!(meta["ratio"], Value::Float(_)));
    }

    #[test]
    fn key_order_is_preserved() {
        let meta = parse_meta("z: 1\na: 2\nm: 3\n").unwrap();
        let keys: Vec<&str> = meta.keys().map(String::as_str).collect();
        assert_eq!(keys, ["z", "a", "m"]);
    }

    #[test]
    fn anchors_are_resolved() {
        let meta =
            parse_meta("created: &id001 2026-01-02 03:04:05+00:00\nupdated: *id001\n").unwrap();
        assert_eq!(meta["created"], meta["updated"]);
    }

    #[test]
    fn a_document_that_copies_too_much_is_unreadable() {
        // Each line is ten of the line before: 10^9 values from a few hundred bytes.
        let mut bomb = String::from("a0: &a0 [x,x,x,x,x,x,x,x,x,x]\n");
        for i in 1..9 {
            let ten = vec![format!("*a{}", i - 1); 10].join(",");
            bomb.push_str(&format!("a{i}: &a{i} [{ten}]\n"));
        }
        assert!(parse_meta(&bomb).is_none());
        let long = format!(
            "a: &a {}\nb: [{}]\n",
            "x".repeat(100_000),
            vec!["*a"; 20].join(",")
        );
        assert!(parse_meta(&long).is_none());
        let nested = format!(
            "a: {}{}{}\n",
            "&n [".repeat(50),
            "x,".repeat(1000),
            "]".repeat(50)
        );
        assert!(parse_meta(&nested).is_none());
        let ordinary = format!("a: &a [p, q]\nb: [{}]\n", vec!["*a"; 100].join(","));
        assert_eq!(parse_meta(&ordinary).unwrap().len(), 2);
    }

    #[test]
    fn nested_maps_load() {
        let meta = parse_meta("extra:\n  nested: yes\n  deep:\n    k: v\n").unwrap();
        let Value::Map(inner) = &meta["extra"] else {
            panic!("not a map")
        };
        assert_eq!(inner["nested"].as_str(), Some("yes"));
    }

    #[test]
    fn malformed_yaml_is_none() {
        assert!(parse_meta("title: [unclosed\n").is_none());
    }

    #[test]
    fn empty_block_is_an_empty_map() {
        assert_eq!(parse_meta("").unwrap().len(), 0);
        assert_eq!(parse_meta("{}").unwrap().len(), 0);
    }
}
