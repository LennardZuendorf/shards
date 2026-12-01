//! The pure three-way merge of one linked task: base (what the last sync agreed on), local
//! (the vault file) and remote (Todoist). No I/O, so every rule is unit-testable.

use std::collections::BTreeSet;

use super::model::Snapshot;

/// One field of a [`Snapshot`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Title,
    Body,
    Tags,
    Priority,
    Due,
    Deadline,
    Section,
    Project,
    Parent,
    State,
}

impl Field {
    /// The name the report and `unsupported push` lines use.
    pub fn name(self) -> &'static str {
        match self {
            Field::Title => "title",
            Field::Body => "body",
            Field::Tags => "tags",
            Field::Priority => "priority",
            Field::Due => "due",
            Field::Deadline => "deadline",
            Field::Section => "section",
            Field::Project => "project",
            Field::Parent => "parent",
            Field::State => "state",
        }
    }

    /// Copy this field of `src` onto `dst`.
    pub fn copy(self, dst: &mut Snapshot, src: &Snapshot) {
        match self {
            Field::Title => dst.title = src.title.clone(),
            Field::Body => dst.body = src.body.clone(),
            Field::Tags => dst.tags = src.tags.clone(),
            Field::Priority => dst.priority = src.priority.clone(),
            Field::Due => dst.due = src.due.clone(),
            Field::Deadline => dst.deadline = src.deadline.clone(),
            Field::Section => dst.section = src.section.clone(),
            Field::Project => dst.project = src.project.clone(),
            Field::Parent => dst.parent = src.parent.clone(),
            Field::State => dst.state = src.state.clone(),
        }
    }
}

/// What the merge decided for one field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldOutcome {
    Same,
    TakeRemote,
    PushLocal,
    Conflict,
}

/// The merged snapshot plus the per-field decisions.
#[derive(Clone, Debug)]
pub struct Merge {
    pub fields: Vec<(Field, FieldOutcome)>,
    pub result: Snapshot,
    /// Fields whose merged value differs from remote and must be sent to Todoist.
    pub push: Vec<Field>,
    pub conflict: bool,
}

fn scalar(base: &str, local: &str, remote: &str) -> (FieldOutcome, String) {
    if local == remote {
        return (FieldOutcome::Same, remote.to_string());
    }
    let local_changed = local != base;
    let remote_changed = remote != base;
    match (local_changed, remote_changed) {
        (false, _) => (FieldOutcome::TakeRemote, remote.to_string()),
        (true, false) => (FieldOutcome::PushLocal, local.to_string()),
        (true, true) => (FieldOutcome::Conflict, remote.to_string()),
    }
}

fn set(values: &[String]) -> BTreeSet<&str> {
    values.iter().map(String::as_str).collect()
}

fn tags(base: &[String], local: &[String], remote: &[String]) -> (FieldOutcome, Vec<String>) {
    let (b, l, r) = (set(base), set(local), set(remote));
    let mut sorted_remote: Vec<String> = r.iter().map(|t| t.to_string()).collect();
    sorted_remote.sort();
    if l == r {
        return (FieldOutcome::Same, sorted_remote);
    }
    let all: BTreeSet<&str> = b.iter().chain(l.iter()).chain(r.iter()).copied().collect();
    let mut merged: Vec<String> = Vec::new();
    let mut conflict = false;
    for tag in all {
        let (in_b, in_l, in_r) = (b.contains(tag), l.contains(tag), r.contains(tag));
        let local_changed = in_l != in_b;
        let remote_changed = in_r != in_b;
        let keep = if local_changed && remote_changed && in_l != in_r {
            conflict = true;
            in_r
        } else if local_changed {
            in_l
        } else {
            in_r
        };
        if keep {
            merged.push(tag.to_string());
        }
    }
    let outcome = if conflict {
        FieldOutcome::Conflict
    } else if merged == sorted_remote {
        FieldOutcome::TakeRemote
    } else {
        FieldOutcome::PushLocal
    };
    (outcome, merged)
}

/// Merge `local` and `remote` against `base`, field by field.
pub fn merge(base: &Snapshot, local: &Snapshot, remote: &Snapshot) -> Merge {
    let mut result = remote.clone();
    let mut fields: Vec<(Field, FieldOutcome)> = Vec::new();

    macro_rules! field {
        ($f:expr, $name:ident) => {{
            let (outcome, value) = scalar(&base.$name, &local.$name, &remote.$name);
            result.$name = value;
            fields.push(($f, outcome));
        }};
    }

    field!(Field::Title, title);
    field!(Field::Body, body);
    let (tag_outcome, merged_tags) = tags(&base.tags, &local.tags, &remote.tags);
    result.tags = merged_tags;
    fields.push((Field::Tags, tag_outcome));
    field!(Field::Priority, priority);
    field!(Field::Due, due);
    field!(Field::Deadline, deadline);
    field!(Field::Section, section);
    field!(Field::Project, project);
    field!(Field::Parent, parent);
    field!(Field::State, state);

    let push = fields
        .iter()
        .filter(|(_, outcome)| *outcome == FieldOutcome::PushLocal)
        .map(|(field, _)| *field)
        .collect();
    let conflict = fields
        .iter()
        .any(|(_, outcome)| *outcome == FieldOutcome::Conflict);
    Merge {
        fields,
        result,
        push,
        conflict,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap() -> Snapshot {
        Snapshot {
            title: "t".into(),
            body: "b".into(),
            tags: vec!["a".into()],
            priority: "p3".into(),
            due: "".into(),
            deadline: "".into(),
            section: "".into(),
            project: "Inbox".into(),
            parent: "".into(),
            state: "open".into(),
        }
    }

    fn outcome(m: &Merge, f: Field) -> FieldOutcome {
        m.fields
            .iter()
            .find(|(x, _)| *x == f)
            .map_or(FieldOutcome::Same, |(_, o)| *o)
    }

    #[test]
    fn identical_snapshots_produce_no_push_and_no_conflict() {
        let s = snap();
        let m = merge(&s, &s, &s);
        assert!(m.push.is_empty());
        assert!(!m.conflict);
        assert_eq!(m.result, s);
        assert!(m.fields.iter().all(|(_, o)| *o == FieldOutcome::Same));
    }

    #[test]
    fn only_local_changed_is_pushed() {
        let base = snap();
        let mut local = snap();
        local.title = "new".into();
        let m = merge(&base, &local, &base);
        assert_eq!(outcome(&m, Field::Title), FieldOutcome::PushLocal);
        assert_eq!(m.result.title, "new");
        assert_eq!(m.push, vec![Field::Title]);
        assert!(!m.conflict);
    }

    #[test]
    fn only_remote_changed_is_taken() {
        let base = snap();
        let mut remote = snap();
        remote.body = "rb".into();
        let m = merge(&base, &base, &remote);
        assert_eq!(outcome(&m, Field::Body), FieldOutcome::TakeRemote);
        assert_eq!(m.result.body, "rb");
        assert!(m.push.is_empty());
    }

    #[test]
    fn both_changed_same_value_is_same() {
        let base = snap();
        let mut both = snap();
        both.due = "2026-12-01".into();
        let m = merge(&base, &both, &both);
        assert_eq!(outcome(&m, Field::Due), FieldOutcome::Same);
        assert!(m.push.is_empty());
        assert!(!m.conflict);
    }

    #[test]
    fn both_changed_differently_is_conflict_and_remote_wins() {
        let base = snap();
        let mut local = snap();
        local.title = "L".into();
        let mut remote = snap();
        remote.title = "R".into();
        let m = merge(&base, &local, &remote);
        assert_eq!(outcome(&m, Field::Title), FieldOutcome::Conflict);
        assert_eq!(m.result.title, "R");
        assert!(m.conflict);
        assert!(!m.push.contains(&Field::Title));
    }

    #[test]
    fn tags_merge_as_a_set() {
        let mut base = snap();
        base.tags = vec!["a".into(), "b".into()];
        let mut local = base.clone();
        local.tags = vec!["a".into(), "b".into(), "l".into()];
        let mut remote = base.clone();
        remote.tags = vec!["b".into(), "r".into()];
        let m = merge(&base, &local, &remote);
        assert_eq!(m.result.tags, vec!["b", "l", "r"]);
        assert_eq!(outcome(&m, Field::Tags), FieldOutcome::PushLocal);
        assert!(m.push.contains(&Field::Tags));
        assert!(!m.conflict);

        // Remote-only change: taken, not pushed.
        let m = merge(&base, &base, &remote);
        assert_eq!(m.result.tags, vec!["b", "r"]);
        assert_eq!(outcome(&m, Field::Tags), FieldOutcome::TakeRemote);
        assert!(m.push.is_empty());
    }

    #[test]
    fn a_local_tag_removal_is_pushed() {
        let mut base = snap();
        base.tags = vec!["a".into(), "x".into()];
        let mut local = base.clone();
        local.tags = vec!["a".into()];
        let remote = base.clone();
        let m = merge(&base, &local, &remote);
        assert!(!m.conflict);
        assert_eq!(m.result.tags, vec!["a"]);
        assert_eq!(m.push, vec![Field::Tags]);
    }

    #[test]
    fn parent_and_project_changes_are_independent_fields() {
        let base = snap();
        let mut local = snap();
        local.parent = "t-1".into();
        let mut remote = snap();
        remote.project = "Work".into();
        let m = merge(&base, &local, &remote);
        assert_eq!(outcome(&m, Field::Parent), FieldOutcome::PushLocal);
        assert_eq!(outcome(&m, Field::Project), FieldOutcome::TakeRemote);
        assert_eq!(m.result.parent, "t-1");
        assert_eq!(m.result.project, "Work");
        assert_eq!(m.push, vec![Field::Parent]);
    }

    #[test]
    fn a_priority_change_alone_pushes_only_priority() {
        let base = snap();
        let mut local = snap();
        local.priority = "p1".into();
        let m = merge(&base, &local, &base);
        assert_eq!(m.push, vec![Field::Priority]);
        assert!(!m.conflict);
    }
}
