#!/bin/sh
# Record tests/fixtures/indexed/search-1.json: one real `indexed.search/1` payload.
#
# Requires `indexed >= v0.0.11` (the `indexed.search/1` contract) and `jq`. Run it by hand on
# a host that has `indexed`; CI never runs it.
#
# Why the fixture exists: every other indexed-path test drives a fake child, and a fake child
# that prints a shape the real binary stopped printing is how #109 shipped (`mode: indexed`,
# `[]`, exit 0). `tests/indexed_conformance.rs` decodes this recording and fails loudly when
# it is not an `indexed.search/1` document.
#
# Re-record:
#   SHARDS_INDEXED_BIN=/path/to/indexed scripts/record-indexed-envelope.sh
# then update the expected scores in `tests/indexed_conformance.rs` if the model moved them.
set -eu

bin="${SHARDS_INDEXED_BIN:-indexed}"
case "$bin" in
  "~/"*) bin="$HOME/${bin#"~/"}" ;;
esac
if ! command -v "$bin" >/dev/null 2>&1; then
  echo "record-indexed-envelope: indexed not found (set SHARDS_INDEXED_BIN)" >&2
  exit 1
fi
if ! command -v jq >/dev/null 2>&1; then
  echo "record-indexed-envelope: jq not found" >&2
  exit 1
fi

repo=$(cd "$(dirname "$0")/.." && pwd -P)
out="$repo/tests/fixtures/indexed/search-1.json"
probe=$(mktemp -d)
probe=$(cd "$probe" && pwd -P)
collection="shards-fixture-$$"
query="how do we avoid risky deploys late in the week"

cleanup() {
  "$bin" index remove "$collection" --force >/dev/null 2>&1 || true
  rm -rf "$probe"
}
trap cleanup EXIT INT TERM

# The probe bodies; `tests/indexed_conformance.rs` writes the same three files.
mkdir -p "$probe/memories"
printf '%s\n' "Never deploy from main on a Friday afternoon; risky deploys late in the week leave nobody around to roll them back." >"$probe/memories/m-a.md"
printf '%s\n' "Small pull requests get reviewed faster and revert cleanly." >"$probe/memories/m-b.md"
printf '%s\n' "Markdown files in the vault are durable; indexes are derived and rebuildable." >"$probe/memories/m-c.md"

"$bin" index create files --path "$probe" --collection "$collection" --force >/dev/null 2>&1
INDEXED_SIMPLE_OUTPUT=1 "$bin" index search "$query" --collection "$collection" \
  --limit 5 --min-relevance 0.15 >"$probe/raw.json" 2>/dev/null

# Pin the shape before writing anything: a recording that is not `indexed.search/1` is the
# exact failure this fixture guards against.
if ! jq -e '.schema == "indexed.search/1" and (.documents | type == "array") and (has("results") | not)' \
  "$probe/raw.json" >/dev/null; then
  echo "record-indexed-envelope: indexed did not print an indexed.search/1 document" >&2
  exit 1
fi

# Machine-specific values become placeholders: the probe root becomes {{ROOT}} and the
# throwaway collection name a stable one, so a re-record only diffs on real changes.
mkdir -p "$(dirname "$out")"
jq --arg root "$probe" --arg collection "$collection" '
  walk(if type == "string"
       then (split($root) | join("{{ROOT}}")) | (if . == $collection then "probe-env" else . end)
       else . end)
' "$probe/raw.json" >"$out"
echo "recorded $out"
