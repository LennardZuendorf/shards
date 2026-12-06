//! `shards_guide`: the playbook, served over MCP.
//!
//! A pure function of the topic and the calling client. It reads no vault and needs no
//! config, so a host with only the MCP server (no skills, no hooks) can still learn the claim
//! protocol. The text comes from the same `SKILL.md` files the plugin ships, embedded at build
//! time, so the two can never drift apart.

use serde_json::{json, Value as Json};

use crate::domain::claim_session::harness_from_client;

const SKILL_SHARDS: &str = include_str!("../../plugins/shards/skills/shards/SKILL.md");
const SKILL_USING: &str = include_str!("../../plugins/shards/skills/using-shards/SKILL.md");

/// Every topic the guide answers, in the order `topics` lists them.
pub const TOPICS: [&str; 5] = [
    "claim",
    "workflow",
    "install",
    "skill:shards",
    "skill:using-shards",
];

const DEFAULT_TOPIC: &str = "claim";

const CLAIM_RULES: &str = "Claim before work, with the call below. Fill `session`: a hook host \
passes the id from the SessionStart `Session:` line; any other host passes its own session id. \
`label` is your role or name, never the task title (plain text, at most 60 characters).\n\
A claim or release from a different session of the same actor is refused as a conflict: pick \
another task, or take over only a claim untouched for 2 days.";

const INSTALL_HEAD: &str = "No config: run `shards init`, then reconnect the MCP server.";

/// The skill text after its frontmatter block.
fn body(skill: &str) -> &str {
    let rest = skill.strip_prefix("---\n").unwrap_or(skill);
    let body = rest.split_once("\n---\n").map_or(rest, |(_, body)| body);
    body.trim_start_matches('\n')
}

/// One `## heading` section of a skill body, up to the next `## ` heading, without trailing blanks.
fn section<'a>(body: &'a str, heading: &str) -> &'a str {
    let marker = format!("## {heading}\n");
    let Some(rest) = body.find(&marker).and_then(|at| body.get(at..)) else {
        return "";
    };
    let after = marker.len();
    let end = rest
        .get(after..)
        .and_then(|tail| tail.find("\n## "))
        .map_or(rest.len(), |at| after + at);
    rest.get(..end).unwrap_or(rest).trim_end()
}

/// The exact claim call for this client. An unknown client gets a `<harness>` placeholder.
fn claim_template(client: &str) -> String {
    let harness = if client.trim().is_empty() {
        "<harness>".to_string()
    } else {
        harness_from_client(client)
    };
    format!(
        "shards_task_claim {{\"task_id\":\"<task id>\",\"strict\":true,\"harness\":\"{harness}\",\
\"session\":\"<session id>\",\"label\":\"<your role>\"}}"
    )
}

/// The guide payload: `{version, topic, text, claim_template, topics}`.
///
/// `topic` defaults to `claim`. An unknown topic is not an error: the text lists the topics.
pub fn guide(topic: Option<&str>, client: &str, version: &str) -> Json {
    let topic = topic.map(str::trim).filter(|t| !t.is_empty());
    let name = topic.unwrap_or(DEFAULT_TOPIC);
    let template = claim_template(client);
    let text = match name {
        "claim" => format!(
            "{CLAIM_RULES}\n\n{template}\n\n{}",
            section(body(SKILL_USING), "Start or resume")
        ),
        "workflow" => body(SKILL_USING).to_string(),
        "install" => format!(
            "{INSTALL_HEAD}\n\n{}",
            section(body(SKILL_SHARDS), "Command surface this playbook assumes")
        ),
        "skill:shards" => SKILL_SHARDS.to_string(),
        "skill:using-shards" => SKILL_USING.to_string(),
        _ => format!("Unknown topic. Topics: {}.", TOPICS.join(", ")),
    };
    json!({
        "version": version,
        "topic": name,
        "text": text,
        "claim_template": template,
        "topics": TOPICS,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn body_strips_frontmatter() {
        assert_eq!(body("---\na: b\n---\n\n# T\nx"), "# T\nx");
        assert_eq!(body("no frontmatter"), "no frontmatter");
    }

    #[test]
    fn section_stops_at_the_next_heading() {
        let text = "# T\n\n## A\none\ntwo\n\n## B\nthree\n";
        assert_eq!(section(text, "A"), "## A\none\ntwo");
        assert_eq!(section(text, "B"), "## B\nthree");
        assert_eq!(section(text, "C"), "");
    }

    #[test]
    fn the_embedded_skills_have_the_sections_the_guide_serves() {
        assert!(!section(body(SKILL_USING), "Start or resume").is_empty());
        assert!(!section(body(SKILL_SHARDS), "Command surface this playbook assumes").is_empty());
    }

    #[test]
    fn the_label_is_a_role_never_what_you_are_doing() {
        let template = claim_template("codex");
        assert!(template.contains("<your role>"), "{template}");
        assert!(CLAIM_RULES.contains("your role or name, never the task title"));
        assert!(!CLAIM_RULES.contains("what you are doing"));
        assert!(!template.contains("what you are doing"));
    }
}
