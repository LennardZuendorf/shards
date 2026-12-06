//! The session identity a task claim carries: which harness holds it, under which session.

use crate::error::{Result, ShardsError};
use crate::fm::Meta;
use crate::model::task::scalar_text;

/// The harness slugs shards knows by name. Any other harness is spelled `other:<slug>`.
pub const HARNESS_SLUGS: [&str; 5] = [
    "claude-code",
    "claude-desktop",
    "cowork",
    "codex",
    "opencode",
];

const MAX_SESSION: usize = 128;
const MAX_LABEL: usize = 60;
const MAX_OTHER_SLUG: usize = 32;
const MAX_QUOTED: usize = 40;
const EXAMPLE: &str =
    "shards_task_claim(task_id=\"t-...\", harness=\"claude-code\", session=\"s-1\", label=\"reviewer\")";

/// A rejected value, quoted for an error: truncated to 40 characters and escaped.
fn quoted(value: &str) -> String {
    format!("{:?}", value.chars().take(MAX_QUOTED).collect::<String>())
}

/// A validated claim identity: harness slug, session id and an optional display label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaimSession {
    pub harness: String,
    pub session: String,
    pub label: Option<String>,
}

/// The session a task is already held under, read tolerantly from its frontmatter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HeldSession {
    pub harness: Option<String>,
    pub session: Option<String>,
}

fn invalid(what: &str, rule: &str) -> ShardsError {
    ShardsError::Validation(format!("invalid {what}: {rule}. Example: {EXAMPLE}"))
}

fn valid_harness(h: &str) -> bool {
    if HARNESS_SLUGS.contains(&h) {
        return true;
    }
    match h.strip_prefix("other:") {
        Some(slug) => {
            !slug.is_empty()
                && slug.chars().count() <= MAX_OTHER_SLUG
                && slug
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        }
        None => false,
    }
}

fn valid_session(s: &str) -> bool {
    let n = s.chars().count();
    (1..=MAX_SESSION).contains(&n)
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'))
}

impl ClaimSession {
    /// Validate a claim identity. A blank label reads as no label.
    pub fn parse(harness: &str, session: &str, label: Option<&str>) -> Result<ClaimSession> {
        if !valid_harness(harness) {
            return Err(invalid(
                &format!("harness={}", quoted(harness)),
                "use claude-code, claude-desktop, cowork, codex, opencode or other:<slug> (lowercase letters, digits, dashes)",
            ));
        }
        if !valid_session(session) {
            return Err(invalid(
                &format!("session={}", quoted(session)),
                "1 to 128 characters from A-Z a-z 0-9 . _ : -",
            ));
        }
        let label = match label.map(str::trim).filter(|l| !l.is_empty()) {
            None => None,
            Some(l) => {
                if l.chars().count() > MAX_LABEL {
                    return Err(invalid("label=\"...\"", "at most 60 characters"));
                }
                if l.chars().any(char::is_control)
                    || l.contains(['[', ']', '<', '>'])
                    || l.contains("://")
                {
                    return Err(invalid(
                        "label=\"...\"",
                        "plain text only: no control characters, newlines, links or markdown brackets",
                    ));
                }
                Some(l.to_string())
            }
        };
        Ok(ClaimSession {
            harness: harness.to_string(),
            session: session.to_string(),
            label,
        })
    }

    /// Resolve the optional tool or flag arguments into a claim identity.
    ///
    /// No arguments is no identity. A `session` makes one: the harness comes from the argument,
    /// else from `default_harness` (the MCP client name). A `harness` or `label` alone is an
    /// error that shows the corrected call.
    pub fn from_args(
        harness: Option<&str>,
        session: Option<&str>,
        label: Option<&str>,
        default_harness: Option<&str>,
    ) -> Result<Option<ClaimSession>> {
        let Some(session) = session else {
            if harness.is_none() && label.is_none() {
                return Ok(None);
            }
            return Err(invalid(
                "arguments: harness and label need a session",
                "add session",
            ));
        };
        let Some(harness) = harness.or(default_harness) else {
            return Err(invalid("arguments: session needs a harness", "add harness"));
        };
        ClaimSession::parse(harness, session, label).map(Some)
    }

    /// Whether `held` is a different live session: the held session id is present and differs
    /// from this one. The harness is not compared, so one session id under two harnesses reads
    /// as the same session.
    pub fn conflicts(&self, held: &HeldSession) -> bool {
        held.session
            .as_deref()
            .is_some_and(|other| other != self.session)
    }
}

/// The harness slug for an MCP `clientInfo.name`. Known clients map to their slug; any other
/// name becomes `other:<slug>` (lowercase letters, digits and dashes, at most 32 characters).
pub fn harness_from_client(name: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "claude-code" => return "claude-code".into(),
        "codex" | "codex-mcp-client" => return "codex".into(),
        "opencode" => return "opencode".into(),
        "claude-ai" | "claude-desktop" => return "claude-desktop".into(),
        _ => {}
    }
    let mut slug = String::new();
    for c in lower.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            slug.push(c);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug: String = slug
        .trim_matches('-')
        .chars()
        .take(MAX_OTHER_SLUG)
        .collect();
    let slug = slug.trim_end_matches('-');
    format!("other:{}", if slug.is_empty() { "unknown" } else { slug })
}

/// Read the held harness and session from task frontmatter. Bad shapes read as absent.
pub fn held_from_meta(meta: &Meta) -> HeldSession {
    HeldSession {
        harness: scalar_text(meta, "claim_harness"),
        session: scalar_text(meta, "claim_session"),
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
    use crate::fm::parse_meta;
    use crate::model::task::{TASK_FIELDS, TASK_V1_FIELD_COUNT};

    #[test]
    fn parse_accepts_allowlisted_and_other_slugs() {
        for h in [
            "claude-code",
            "claude-desktop",
            "cowork",
            "codex",
            "opencode",
        ] {
            let c = ClaimSession::parse(h, "abc-123", Some("reviewer")).unwrap();
            assert_eq!(c.harness, h);
            assert_eq!(c.session, "abc-123");
            assert_eq!(c.label.as_deref(), Some("reviewer"));
        }
        let c = ClaimSession::parse("other:my-tool", "a.b_c:d-1", None).unwrap();
        assert_eq!(c.harness, "other:my-tool");
        assert_eq!(c.label, None);
        assert!(ClaimSession::parse("claude-code", "s", Some("   "))
            .unwrap()
            .label
            .is_none());
        let max = "s".repeat(128);
        assert!(ClaimSession::parse("codex", &max, Some(&"l".repeat(60))).is_ok());
        for bad in [
            "",
            "Claude-Code",
            "unknown",
            "other:",
            "other:Bad Slug",
            "other:a/b",
        ] {
            let e = ClaimSession::parse(bad, "s", None).unwrap_err();
            assert!(matches!(e, ShardsError::Validation(_)), "{bad}");
            assert!(e.to_string().contains("harness=\"claude-code\""), "{e}");
        }
    }

    #[test]
    fn parse_rejects_label_over_60_chars() {
        let e = ClaimSession::parse("codex", "s", Some(&"l".repeat(61))).unwrap_err();
        assert!(matches!(e, ShardsError::Validation(_)));
        assert!(e.to_string().contains("label=\""), "{e}");
        // Multibyte characters count as characters, not bytes.
        assert!(ClaimSession::parse("codex", "s", Some(&"é".repeat(60))).is_ok());
    }

    #[test]
    fn parse_rejects_markdown_link_newline_and_nul_in_label() {
        for bad in [
            "see [x](http://e.com)",
            "a\nb",
            "a\0b",
            "a\rb",
            "go http://x.io",
            "[x]",
        ] {
            let e = ClaimSession::parse("codex", "s", Some(bad)).unwrap_err();
            assert!(matches!(e, ShardsError::Validation(_)), "{bad:?}");
            assert!(e.to_string().contains("label=\""), "{e}");
        }
    }

    #[test]
    fn parse_rejects_session_with_spaces_or_over_128_chars() {
        for bad in ["", "a b", "a\nb", "a/b", "é"] {
            let e = ClaimSession::parse("codex", bad, None).unwrap_err();
            assert!(matches!(e, ShardsError::Validation(_)), "{bad:?}");
            assert!(e.to_string().contains("session=\""), "{e}");
        }
        assert!(ClaimSession::parse("codex", &"s".repeat(129), None).is_err());
    }

    #[test]
    fn conflicts_only_when_both_sessions_present_and_differ() {
        let me = ClaimSession::parse("codex", "s1", None).unwrap();
        let held = |h: Option<&str>, s: Option<&str>| HeldSession {
            harness: h.map(String::from),
            session: s.map(String::from),
        };
        assert!(me.conflicts(&held(Some("codex"), Some("s2"))));
        assert!(!me.conflicts(&held(Some("codex"), Some("s1"))));
        assert!(!me.conflicts(&held(Some("codex"), None)));
        assert!(!me.conflicts(&held(None, None)));
    }

    #[test]
    fn same_session_under_a_different_harness_is_not_a_conflict() {
        let me = ClaimSession::parse("codex", "s1", None).unwrap();
        let held = HeldSession {
            harness: Some("claude-code".into()),
            session: Some("s1".into()),
        };
        assert!(!me.conflicts(&held));
    }

    #[test]
    fn errors_quote_truncated_input_and_show_a_valid_example() {
        let long = format!("{}SECRET-TAIL", "a b ".repeat(20));
        let e = ClaimSession::parse("codex", &long, None)
            .unwrap_err()
            .to_string();
        assert!(!e.contains("SECRET-TAIL"), "{e}");
        assert!(e.contains("session=\"a b a b"), "{e}");
        assert!(e.contains("session=\"s-1\""), "{e}");
        assert!(!e.contains("<session-id>"), "{e}");
        let e = ClaimSession::parse("bad\nvalue", "s", None)
            .unwrap_err()
            .to_string();
        assert!(e.contains("\\n") && !e.contains('\n'), "{e}");
        // The example itself must validate.
        assert!(ClaimSession::parse("claude-code", "s-1", Some("reviewer")).is_ok());
    }

    #[test]
    fn from_args_resolves_defaults_and_rejects_orphans() {
        let some = |h, s, l, d| ClaimSession::from_args(h, s, l, d);
        assert_eq!(some(None, None, None, Some("codex")).unwrap(), None);
        let c = some(None, Some("s-1"), None, Some("codex"))
            .unwrap()
            .unwrap();
        assert_eq!((c.harness.as_str(), c.session.as_str()), ("codex", "s-1"));
        let c = some(Some("opencode"), Some("s-1"), Some("x"), Some("codex"))
            .unwrap()
            .unwrap();
        assert_eq!(c.harness, "opencode");
        for bad in [
            some(Some("codex"), None, None, None),
            some(None, None, Some("x"), None),
            some(None, Some("s-1"), None, None),
        ] {
            let e = bad.unwrap_err();
            assert!(matches!(e, ShardsError::Validation(_)));
            assert!(e.to_string().contains("session=\"s-1\""), "{e}");
        }
    }

    #[test]
    fn client_names_map_to_harness_slugs() {
        for (name, want) in [
            ("claude-code", "claude-code"),
            ("codex", "codex"),
            ("opencode", "opencode"),
            ("claude-ai", "claude-desktop"),
            ("claude-desktop", "claude-desktop"),
            ("My Tool!", "other:my-tool"),
            ("  ", "other:unknown"),
        ] {
            assert_eq!(harness_from_client(name), want, "{name}");
        }
        let long = harness_from_client(&"x".repeat(100));
        assert!(valid_harness(&long), "{long}");
        assert!(valid_harness(&harness_from_client("Ünï")));
    }

    #[test]
    fn held_from_meta_reads_scalars_and_bad_shapes_as_absent() {
        let m = parse_meta("claim_harness: codex\nclaim_session: 42\n").unwrap();
        let h = held_from_meta(&m);
        assert_eq!(h.harness.as_deref(), Some("codex"));
        assert_eq!(h.session.as_deref(), Some("42"));
        let m = parse_meta("claim_harness: [a]\nclaim_session: {k: v}\n").unwrap();
        assert_eq!(held_from_meta(&m), HeldSession::default());
        assert_eq!(held_from_meta(&Meta::new()), HeldSession::default());
    }

    #[test]
    fn task_fields_end_with_claim_keys() {
        let f = TASK_FIELDS.fields();
        assert_eq!(f.len(), TASK_V1_FIELD_COUNT + 18);
        assert_eq!(
            f[f.len() - 5..],
            [
                "todoist_digest",
                "claim_harness",
                "claim_session",
                "claim_label",
                "claim_link"
            ]
        );
    }

    #[test]
    fn wrong_shaped_claim_session_reads_as_absent() {
        use crate::domain::select::FromMeta;
        use crate::model::task::Task;
        let base = "id: t-A1\ntype: task\ntitle: T\ncreated: 2026-01-01T00:00:00Z\n\
                    updated: 2026-01-02T00:00:00Z\n";
        let t = Task::from_meta(
            &parse_meta(&format!(
            "{base}claim_harness: [a]\nclaim_session: {{k: v}}\nclaim_label: [x]\nclaim_link: [y]\n"
        ))
            .unwrap(),
        )
        .unwrap();
        assert!(t.claim_harness.is_none() && t.claim_session.is_none());
        assert!(t.claim_label.is_none() && t.claim_link.is_none());
        let t = Task::from_meta(&parse_meta(&format!(
            "{base}claim_harness: codex\nclaim_session: s1\nclaim_label: me\nclaim_link: \"x://y\"\n"
        )).unwrap()).unwrap();
        assert_eq!(t.claim_harness.as_deref(), Some("codex"));
        assert_eq!(t.claim_session.as_deref(), Some("s1"));
        assert_eq!(t.claim_label.as_deref(), Some("me"));
        assert_eq!(t.claim_link.as_deref(), Some("x://y"));
    }
}
