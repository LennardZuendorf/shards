//! Structured human output from a daemon worker. Only the terminal process applies styles.
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{out, task};
use crate::ctx::Ctx;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RowFormat {
    Task,
    AdoptedNote,
    Note,
    Memory,
    Asset,
    Activity,
    Context,
    Session,
}

impl RowFormat {
    pub fn render(self, value: &Value) -> String {
        match self {
            Self::Task => task::row(value),
            Self::AdoptedNote => super::note::adopted_row(value),
            Self::Note => super::note::list_row(value),
            Self::Memory => super::memory::list_row(value),
            Self::Asset => super::asset::list_row(value),
            Self::Activity => super::lens::activity_row(value),
            Self::Context => super::lens::context_row(value),
            Self::Session => super::lens::session_row(value),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum DetailFormat {
    Note,
    Task,
    Memory,
    Asset,
    Status,
    Project,
    Related,
    Path,
    Content,
    AssetGc,
}

impl DetailFormat {
    pub fn render(self, value: &Value) -> String {
        let field = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
        let metadata = match self {
            Self::Note => super::note::meta_block(value),
            Self::Task => super::task::detail_block(value),
            Self::Memory => super::memory::meta_block(value),
            Self::Asset => super::asset::meta_block(value),
            Self::Status => return super::admin::status_block(value),
            Self::Project => return super::lens::project_block(value),
            Self::AssetGc => return super::asset::gc_block(value),
            Self::Related => {
                return value
                    .get("related")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            Self::Path => return field("path").to_owned(),
            Self::Content => return field("content").to_owned(),
        };
        match value.get("body").and_then(Value::as_str) {
            Some(body) => format!("{metadata}\n\n{body}"),
            None => metadata,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Block {
    Text {
        text: String,
        stderr: bool,
    },
    Notice {
        text: String,
    },
    Mutation {
        verb: String,
        id: String,
    },
    Detail {
        value: Value,
        format: DetailFormat,
    },
    Table {
        entries: Vec<Value>,
        format: RowFormat,
        key: Option<String>,
        total: usize,
    },
}

impl Block {
    pub fn render(self, ctx: &Ctx) {
        match self {
            Self::Text { text, stderr: true } => out::emit_rendered("", &text),
            Self::Text {
                text,
                stderr: false,
            } => out::emit_rendered(&text, ""),
            Self::Notice { text } => out::notice(ctx, &text),
            Self::Mutation { verb, id } => out::line(&format!("{verb} {}", ctx.style().dim(&id))),
            Self::Detail { value, format } => out::line(&format.render(&value)),
            Self::Table {
                entries,
                format,
                key,
                total,
            } => {
                let tasks = key.as_deref() == Some("tasks");
                let lines: Vec<_> = entries.iter().map(|entry| format.render(entry)).collect();
                let style = ctx.style();
                for line in style.table(&lines, if tasks { &[2] } else { &[] }) {
                    out::line(&line);
                }
                if let Some(key) = key.filter(|_| style.enabled) {
                    out::line(&style.footer(&out::footer_parts(&key, &entries, total)));
                }
            }
        }
    }
}
