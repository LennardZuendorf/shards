//! A claim on a linked vault is put to the hub at once, so two machines do not both work on one
//! task. See the contract, "Claims".

use std::sync::mpsc;
use std::time::Duration;

use super::pass::{self, Options};
use super::{link, record, state};
use crate::config::Config;
use crate::domain::tasks;
use crate::error::{Result, ShardsError};
use crate::model::common::meta_str;

/// The longest a claim waits for the hub.
const LIMIT: Duration = Duration::from_secs(3);

/// Run one pass for the claim of `id` that was just written. `Ok(false)`: the hub has it.
/// `Ok(true)`: no answer in time, so the claim stands for now. A claim the hub gave to someone
/// else is the same conflict a local loss is.
///
/// The caller must not hold the task's entity lock: the pass takes it.
pub(crate) fn confirm(cfg: &Config, id: &str, claimer: &str) -> Result<bool> {
    let vault = cfg.vault();
    let lost_before = state::status(vault).lost_claims;
    let (done, outcome) = mpsc::channel();
    let owned = cfg.clone();
    // A pass that outlasts the limit finishes by itself; a pass is safe to abandon.
    std::thread::spawn(move || {
        let result =
            link::client(&owned).and_then(|client| pass::run(&owned, &client, Options::default()));
        let _ = done.send(result.is_ok());
    });
    let passed = outcome.recv_timeout(LIMIT).unwrap_or(false);

    // Judged from disk, because the daemon's own pass may have carried the claim.
    let holder_in = |text: &str| {
        record::parse(text)
            .and_then(|doc| meta_str(&doc.meta, "claimed_by").map(str::to_string))
            .filter(|holder| !holder.is_empty())
    };
    let lost = state::status(vault)
        .lost_claims
        .into_iter()
        .rev()
        .find(|claim| claim.id == id && !lost_before.contains(claim))
        .map(|claim| claim.holder)
        .or_else(|| {
            let file = format!("{id}.md");
            tasks::task_files(cfg)
                .iter()
                .find(|path| path.file_name().is_some_and(|name| name == file.as_str()))
                .and_then(|path| std::fs::read_to_string(path).ok())
                .and_then(|text| holder_in(&text))
                .filter(|holder| holder != claimer)
        });
    if let Some(existing_owner) = lost {
        return Err(ShardsError::ClaimConflict {
            noun: "task",
            task_id: id.to_string(),
            existing_owner,
        });
    }
    let agreed = state::load_base(vault, id)
        .ok()
        .flatten()
        .and_then(|base| holder_in(&base.text));
    Ok(!(passed && agreed.as_deref() == Some(claimer)))
}
