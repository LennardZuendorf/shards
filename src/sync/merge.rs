//! The hub's merge of one task: pure, so that it behaves the same natively and in the Worker.
//!
//! Every rule follows one constraint: a reply can be lost after the hub stored a change, so
//! merging the same change into its own result must give that result again. Where both sides
//! differ, the hub wins ties and the stored `updated` is never older than a hub value's.

use chrono::{DateTime, TimeDelta, Utc};

use crate::domain::taskline;
use crate::domain::tasks::{fold_editor_line, validated};
use crate::fm::{dump_doc, Doc, Meta, Value};
use crate::model::common::{meta_str, meta_time, ordered, ts_value};
use crate::model::task::{is_terminal, TASK_FIELDS};
use crate::sync::record;
use crate::timefmt::Zone;

/// The keys that only mean something together: who holds a task and how it ended.
const CLAIM_UNIT: [&str; 7] = [
    "status",
    "claimed_by",
    "completed",
    "claim_harness",
    "claim_session",
    "claim_label",
    "claim_link",
];
/// Lists that are really sets: both sides' additions and removals apply.
const SETS: [&str; 4] = ["tags", "related", "blocks", "blocked_by"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Hub,
    Incoming,
}

/// What a merge produced.
#[derive(Clone, Debug)]
pub struct Merged {
    /// The text to store, in canonical form.
    pub doc: Doc,
    /// The result holds something the incoming text did not.
    pub combined: bool,
    /// The side whose whole text must be kept, because part of it lost.
    pub keep: Option<Side>,
    /// Who holds the claim the incoming side did not get.
    pub claim_lost: Option<String>,
}

/// A task text in the form Shards writes it, with an editor's not yet absorbed change to the
/// managed line folded in. `None` without readable frontmatter.
///
/// `edited` stands in for "now", so the same input always gives the same text.
pub fn normalize(text: &str, edited: DateTime<Utc>, zone: Zone) -> Option<Doc> {
    let mut doc = record::parse(text)?;
    let stamped = doc.meta.get("updated").cloned();
    let before = meta_time(&doc.meta, "updated");
    fold_editor_line(
        &mut doc,
        Some(edited.date_naive()),
        zone.wall(edited).date(),
    );
    // A folded tick is dated at midnight, which must not move `updated` backwards.
    if let Some(stamped) = stamped.filter(|_| meta_time(&doc.meta, "updated") < before) {
        doc.meta.insert("updated".into(), stamped);
    }
    let (line, body) = taskline::canonical(&doc.meta, &doc.body);
    if let Some(line) = line {
        doc.meta
            .insert("line_digest".into(), Value::str(taskline::digest(&line)));
    }
    // Trimmed as the reader trims it, so a stored text merges like a fresh one.
    doc.body = body.trim().to_string();
    Some(ordered(&TASK_FIELDS, &doc))
}

/// A text without the stamps that follow from it, so that two can be compared for what they say.
fn content(doc: &Doc) -> String {
    let mut doc = doc.clone();
    doc.meta.shift_remove("updated");
    doc.meta.shift_remove("line_digest");
    dump_doc(&doc)
}

/// Shards stamps `updated` just before it saves the file. An edit time this close is that save, not
/// a later edit, and restamping it would send every ordinary change back to its laptop.
const SAVE_DELAY: TimeDelta = TimeDelta::milliseconds(250);

/// [`normalize`] for a text a device sent: its `updated` is never later than the edit, which
/// the hub has already limited to its own time. A text that differs from `before` in content is
/// dated by the edit: an editor saves without touching `updated`, and the next merge must still
/// see which of two edits was later.
pub fn incoming_doc(
    text: &str,
    before: Option<&Doc>,
    edited: DateTime<Utc>,
    zone: Zone,
) -> Option<Doc> {
    let mut doc = normalize(text, edited, zone)?;
    let updated = meta_time(&doc.meta, "updated");
    let changed = before.is_none_or(|before| content(before) != content(&doc));
    if updated.is_some_and(|at| at > edited || (edited - at > SAVE_DELAY && changed)) {
        doc.meta.insert("updated".into(), ts_value(&edited));
    }
    Some(doc)
}

/// Merge `incoming` into `hub`, both derived from `base`. `edited` is when the incoming edit was
/// made, already limited to hub time. `None` when the hub or incoming text cannot be read.
pub fn merge(
    base: Option<&str>,
    hub: &str,
    incoming: &str,
    edited: DateTime<Utc>,
    zone: Zone,
) -> Option<Merged> {
    let base = base.and_then(|text| normalize(text, edited, zone));
    let ours = normalize(hub, edited, zone)?;
    // Without a base, a text that says what the hub says is no edit of it.
    let theirs = incoming_doc(incoming, base.as_ref().or(Some(&ours)), edited, zone)?;
    let unchanged = |side: &Doc| base.as_ref().is_some_and(|b| dump_doc(b) == dump_doc(side));

    let (doc, keep, claim_lost) = if dump_doc(&ours) == dump_doc(&theirs) || unchanged(&theirs) {
        (ours.clone(), None, None)
    } else if unchanged(&ours) {
        (theirs.clone(), None, None)
    } else {
        combine(base.as_ref(), &ours, &theirs, edited)
    };

    let id = meta_str(&theirs.meta, "id").unwrap_or_default();
    let (doc, keep, claim_lost) = if validated(&doc.meta, id).is_ok() {
        (doc, keep, claim_lost)
    } else {
        (ours.clone(), Some(Side::Incoming), None)
    };
    // Nothing taken in: the hub's stamp stays, however often the change is sent.
    let doc = if content(&doc) == content(&ours) {
        ours
    } else {
        doc
    };
    Some(Merged {
        combined: dump_doc(&doc) != dump_doc(&theirs),
        doc,
        keep,
        claim_lost,
    })
}

/// Both sides changed (or there is no base to say which did).
fn combine(
    base: Option<&Doc>,
    hub: &Doc,
    incoming: &Doc,
    edited: DateTime<Utc>,
) -> (Doc, Option<Side>, Option<String>) {
    let hub_updated = meta_time(&hub.meta, "updated");
    let incoming_wins = hub_updated.is_none_or(|at| edited > at);
    let later = if incoming_wins {
        Side::Incoming
    } else {
        Side::Hub
    };
    let mut lost_something = false;
    let empty = Meta::new();
    let base_meta = base.map_or(&empty, |b| &b.meta);
    let mut meta = hub.meta.clone();

    let keys: Vec<&String> = hub
        .meta
        .keys()
        .chain(incoming.meta.keys().filter(|k| !hub.meta.contains_key(*k)))
        .collect();
    for key in keys {
        let name = key.as_str();
        if matches!(name, "id" | "created" | "updated" | "line_digest")
            || CLAIM_UNIT.contains(&name)
        {
            continue;
        }
        let (b, h, i) = (
            present(base_meta, name),
            present(&hub.meta, name),
            present(&incoming.meta, name),
        );
        if h == i {
            continue;
        }
        if SETS.contains(&name) {
            if let (Some(b), Some(h), Some(i)) = (items(b), items(h), items(i)) {
                meta.insert(key.clone(), Value::List(merge_set(b, h, i)));
                continue;
            }
        }
        // Without a base an absent value says nothing, so the side that has one supplies it.
        let side = if (base.is_some() && h == b) || (base.is_none() && h.is_none()) {
            Side::Incoming
        } else if (base.is_some() && i == b) || (base.is_none() && i.is_none()) {
            Side::Hub
        } else {
            // The writer stamp follows the winner but is never worth keeping a version for.
            lost_something |= name != "updated_by";
            later
        };
        if side == Side::Incoming {
            copy(&mut meta, &incoming.meta, name);
        }
    }

    let claim = merge_claim(base.map(|b| &b.meta), &hub.meta, &incoming.meta, later);
    lost_something |= claim.conflict;
    if claim.side == Side::Incoming {
        for name in CLAIM_UNIT {
            copy(&mut meta, &incoming.meta, name);
        }
    }

    // A refused takeover leaves the holder's stamp, so that sending it again is refused again.
    if claim.lost.is_some() {
        copy(&mut meta, &hub.meta, "updated_by");
    }

    if meta_time(&incoming.meta, "updated") > hub_updated {
        copy(&mut meta, &incoming.meta, "updated");
    }

    let id = meta_str(&hub.meta, "id").unwrap_or_default();
    let split = |doc: &Doc| {
        let (line, rest) = taskline::split(&doc.body, id);
        (line.map(|l| l.extra).unwrap_or_default(), rest.to_string())
    };
    let (hub_extra, hub_rest) = split(hub);
    let (incoming_extra, incoming_rest) = split(incoming);
    let base_parts = base.map(split);
    let base_extra = base_parts.as_ref().map(|p| p.0.as_str());
    // The part of the line Shards does not own, by the rules of a field: without a base an
    // empty one says nothing.
    let extra = if hub_extra == incoming_extra
        || Some(incoming_extra.as_str()) == base_extra
        || (base.is_none() && incoming_extra.is_empty())
    {
        hub_extra
    } else if Some(hub_extra.as_str()) == base_extra || (base.is_none() && hub_extra.is_empty()) {
        incoming_extra
    } else {
        lost_something = true;
        if incoming_wins {
            incoming_extra
        } else {
            hub_extra
        }
    };
    let base_rest = base_parts.as_ref().map(|p| p.1.as_str());
    let rest = merge_body(base_rest, &hub_rest, &incoming_rest).unwrap_or_else(|| {
        lost_something = true;
        if incoming_wins {
            incoming_rest
        } else {
            hub_rest
        }
    });

    let body = match taskline::render(&meta, &extra) {
        Some(line) => {
            meta.insert("line_digest".into(), Value::str(taskline::digest(&line)));
            taskline::with_line(&rest, id, &line)
        }
        None => rest,
    };
    let doc = ordered(&TASK_FIELDS, &Doc::new(meta, body.trim()));
    let keep = lost_something.then_some(match later {
        Side::Hub => Side::Incoming,
        Side::Incoming => Side::Hub,
    });
    (doc, keep, claim.lost)
}

/// A value, with an explicit null read as absent.
fn present<'a>(meta: &'a Meta, key: &str) -> Option<&'a Value> {
    meta.get(key).filter(|v| !v.is_null())
}

fn copy(into: &mut Meta, from: &Meta, key: &str) {
    match from.get(key) {
        Some(value) => {
            into.insert(key.to_string(), value.clone());
        }
        None => {
            into.shift_remove(key);
        }
    }
}

fn items(value: Option<&Value>) -> Option<&[Value]> {
    match value {
        None => Some(&[]),
        Some(Value::List(items)) => Some(items),
        Some(_) => None,
    }
}

/// Base order, then the hub's additions, then the incoming ones, without what either side removed.
fn merge_set(base: &[Value], hub: &[Value], incoming: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for item in base.iter().chain(hub).chain(incoming) {
        let removed = base.contains(item) && !(hub.contains(item) && incoming.contains(item));
        if !removed && !out.contains(item) {
            out.push(item.clone());
        }
    }
    out
}

struct Claim {
    side: Side,
    lost: Option<String>,
    /// Two different endings: the losing one is worth keeping.
    conflict: bool,
}

fn merge_claim(base: Option<&Meta>, hub: &Meta, incoming: &Meta, later: Side) -> Claim {
    let unit = |m: &Meta| CLAIM_UNIT.map(|key| present(m, key).cloned());
    let status = |m: &Meta| meta_str(m, "status").unwrap_or("open").to_string();
    let holder = |m: &Meta| meta_str(m, "claimed_by").map(str::to_string);
    let take = |side| Claim {
        side,
        lost: None,
        conflict: false,
    };
    let refuse = |lost| Claim {
        side: Side::Hub,
        lost,
        conflict: false,
    };

    // A recurring finish leaves the task open, so a new `completed` is what marks it.
    let finished = |m: &Meta| {
        is_terminal(&status(m))
            || base.is_some_and(|b| {
                present(m, "completed").is_some()
                    && present(m, "completed") != present(b, "completed")
            })
    };
    if unit(hub) == unit(incoming) {
        return take(Side::Hub);
    }
    if let Some(base) = base {
        if unit(incoming) == unit(base) {
            return take(Side::Hub);
        }
        if unit(hub) == unit(base) {
            // A takeover is refused when the holder has written since the base: they are still
            // on the task. An ending is not a takeover.
            let wrote = |who: &str| meta_str(hub, "updated_by") == Some(who);
            return match (holder(base), holder(incoming)) {
                (Some(x), Some(y)) if x != y && !finished(incoming) && wrote(&x) => refuse(Some(x)),
                _ => take(Side::Incoming),
            };
        }
    }
    // Against a task that had already ended, the other side reopened it: that is no claim for an
    // ending to beat, but the same field changed on both sides.
    let had_ended = base.is_some_and(|b| is_terminal(&status(b)));
    match (finished(hub), finished(incoming)) {
        // Both finished: one of the two endings stands, so a series never advances twice.
        (h, i) if (h && i) || (had_ended && (h || i)) => Claim {
            side: later,
            lost: None,
            conflict: status(hub) != status(incoming),
        },
        (true, false) => refuse(holder(hub).filter(|h| holder(incoming).is_some_and(|i| i != *h))),
        (false, true) => take(Side::Incoming),
        _ => match (holder(hub), holder(incoming)) {
            (Some(h), Some(i)) => {
                let session = |m: &Meta| meta_str(m, "claim_session").map(str::to_string);
                let other_session =
                    matches!((session(hub), session(incoming)), (Some(a), Some(b)) if a != b);
                refuse((h != i || other_session).then_some(h))
            }
            (Some(_), None) => take(Side::Hub),
            (None, Some(_)) => take(Side::Incoming),
            (None, None) => take(later),
        },
    }
}

/// Merge the bodies below the managed line. `None` when the same lines changed on both sides.
///
/// A line merge can repeat an addition when it is run again on its own result, where repeated
/// lines make the alignment ambiguous. Such a result counts as a clash, so a retry is safe.
fn merge_body(base: Option<&str>, hub: &str, incoming: &str) -> Option<String> {
    let merged = merge_lines(base, hub, incoming)?;
    let again = merge_lines(base, &merged, incoming)?;
    (again == merged).then_some(merged)
}

fn merge_lines(base: Option<&str>, hub: &str, incoming: &str) -> Option<String> {
    if hub == incoming {
        return Some(hub.to_string());
    }
    let base = base?;
    if hub == base {
        return Some(incoming.to_string());
    }
    if incoming == base {
        return Some(hub.to_string());
    }
    // Only additions at the end: keep both, the hub's first.
    let tail = |side: &str| {
        side.strip_prefix(base)
            .filter(|t| base.is_empty() || t.starts_with('\n'))
            .map(str::to_string)
    };
    if let (Some(ours), Some(theirs)) = (tail(hub), tail(incoming)) {
        // Additions that start alike (a heading, or what an earlier request already stored)
        // keep that start once. The hub already holding the rest is a retry.
        let rest = after_shared_start(&ours, &theirs);
        if has_lines(&ours, rest) {
            return Some(hub.to_string());
        }
        let gap = if rest.starts_with('\n') { "" } else { "\n\n" };
        return Some(format!("{hub}{gap}{rest}"));
    }
    let lines = |s: &str| format!("{s}\n");
    let merged = diffy::merge(&lines(base), &lines(hub), &lines(incoming)).ok()?;
    // Trailing space is not stored, so it must not differ between a result and its re-read.
    Some(merged.trim_end().to_string())
}

/// What `theirs` says after the whole lines it starts with in common with `ours`; all of it when
/// they share no line with text.
fn after_shared_start<'a>(ours: &str, theirs: &'a str) -> &'a str {
    let text = theirs.trim_start_matches('\n');
    let mut ours = ours.trim_start_matches('\n').split('\n');
    let (mut at, mut shared) = (0, 0);
    for line in text.split('\n') {
        if ours.next() != Some(line) {
            break;
        }
        at += line.len();
        if !line.is_empty() {
            shared = at;
        }
        at += 1;
    }
    match text.get(shared..) {
        Some(rest) if shared > 0 => rest,
        _ => theirs,
    }
}

/// Whether `block` stands in `text` as whole lines.
fn has_lines(text: &str, block: &str) -> bool {
    let block = block.trim_matches('\n');
    block.is_empty() || format!("\n{text}\n").contains(&format!("\n{block}\n"))
}
