#!/usr/bin/env bash
# Run the live-link smoke test against built debug binaries, or pass their directory as $1.
set -Eeuo pipefail
trap 'printf "Forwarding smoke test failed at line %s\n" "$LINENO" >&2' ERR

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd)
binaries=$(cd -- "${1:-"$root/target/debug"}" && pwd)
test -x "$binaries/shards-server"
test -x "$binaries/shards-daemon"
test -x "$binaries/shards"

fixture=$(mktemp -d)
hub_pid=
daemon_pid=
cleanup() {
  local status=$?
  if [[ -n $daemon_pid ]]; then kill "$daemon_pid" 2>/dev/null || true; wait "$daemon_pid" 2>/dev/null || true; fi
  if [[ -n $hub_pid ]]; then kill "$hub_pid" 2>/dev/null || true; wait "$hub_pid" 2>/dev/null || true; fi
  if (( status != 0 )); then cat "$fixture"/{hub,daemon}.log 2>/dev/null || true; fi
  rm -rf -- "$fixture"
}
trap cleanup EXIT

mkdir -p "$fixture"/{data,vault,home,run}
chmod 700 "$fixture/run"
admin=0123456789abcdef0123456789abcdef
env -i HOME="$fixture/home" SHARDS_DATA_DIR="$fixture/data" ADMIN_SECRET="$admin" PORT=0 \
  "$binaries/shards-server" serve >"$fixture/hub.log" 2>&1 &
hub_pid=$!
port=
for _ in {1..100}; do
  port=$(sed -nE 's/^shards-server listening on .*:([0-9]+)$/\1/p' "$fixture/hub.log")
  [[ -n $port ]] && break
  kill -0 "$hub_pid"
  sleep 0.1
done
test -n "$port"
hub="http://127.0.0.1:$port"

http() {
  local method=$1 path=$2 token=$3 body=$4
  curl --noproxy '*' -fsS --max-time 25 -X "$method" "$hub/$path" \
    -H "Authorization: Bearer $token" -H 'Content-Type: application/json' \
    -H 'Accept: application/json, text/event-stream' --data "$body"
}

mcp() {
  local tool=$1 args=$2
  local wire
  wire=$(jq -cn --arg name "$tool" --argjson args "$args" \
    --arg request "${3:-}" --argjson lookup "${4:-false}" --argjson repair "${5:-false}" '
      {jsonrpc:"2.0",id:1,method:"tools/call",params:{name:$name,arguments:$args}} |
      if $request == "" then . else
        .params._meta = {"shards/requestId":$request,"shards/outcome":$lookup} + (if $repair then {"shards/reconcile":true} else {} end)
      end')
  http POST mcp "$agent" "$wire" | sed -n -e 's/^data: //p' -e '/^{/p'
}

mcp_value() {
  jq -e 'if .result.isError == true or .error then error(.|tostring) else .result.content[0].text | fromjson end'
}

http PUT admin/vault "$admin" '{"owner":"owner","timezone":"UTC","members":["bot","viewer"]}' >/dev/null
device=$(http POST admin/tokens "$admin" '{"device":"laptop","days":1,"forwarding":true}' | jq -er .token)
agent=$(http POST admin/tokens "$admin" \
  '{"agent":"bot","spaces":["tasks","notes","memories","scratch","assets"],"access":"write","allow":["notes:adopt"],"days":1,"profile":"compact"}' |
  jq -er .token)
mcp shards_note_query '{"op":"list"}' |
  jq -e '.result.content[0].text | fromjson | .kind == "vault_unavailable" and .outcome == "not_started"' >/dev/null

config="$fixture/config.toml"
cat >"$config" <<CONFIG
[core]
vault_path = "$fixture/vault"
me = "owner"

[tasks]
collections = ["owner", "bot", "viewer"]

[sync]
hub = "$hub"
forwarding = true
CONFIG

env -i HOME="$fixture/home" XDG_RUNTIME_DIR="$fixture/run" SHARDS_SYNC_TOKEN="$device" \
  SHARDS_CORE_SOCKET="$fixture/core.sock" \
  "$binaries/shards-daemon" --service --no-idle --config "$config" >"$fixture/daemon.log" 2>&1 &
daemon_pid=$!

ready=
for _ in {1..50}; do
  kill -0 "$daemon_pid"
  response=$(mcp shards_note_query '{"op":"list"}')
  if jq -e '.result.isError != true and .result.content[0].text != null' <<<"$response" >/dev/null; then
    ready=yes
    break
  fi
  sleep 0.2
done
test "$ready" = yes

project=$(mcp shards_note_write \
  '{"op":"create","title":"Live link project","note_type":"project","body":"Forwarded project body"}' |
  mcp_value | jq -er '.id | select(startswith("n-"))')
mcp shards_project "$(jq -cn --arg id "$project" '{project_id:$id}')" | mcp_value |
  jq -e --arg id "$project" '.project.id == $id' >/dev/null
mcp shards_note_write "$(jq -cn --arg id "$project" '{op:"append",target:$id,text:"Only appended once"}')" |
  mcp_value | jq -e --arg id "$project" '.id == $id' >/dev/null
mcp shards_note_query "$(jq -cn --arg id "$project" '{op:"get",id:$id}')" | mcp_value |
  jq -e --arg id "$project" '.id == $id and .owner == "bot" and (.body | contains("Only appended once"))' >/dev/null

note="$fixture/vault/notes/projects/$project.md"
test "$(awk '/Only appended once/{n++} END{print n+0}' "$note")" = 1
test ! -e "$fixture/data/vault/notes/projects/$project.md"

printf '# Local import\n\nOriginal body.\n' >"$fixture/vault/notes/import.md"
adopt_request=abcdeffedcba01234567890123456789
adopt_args='{"paths":["import.md","missing.md"],"owner":"bot"}'
adopted=$(mcp shards_note_adopt "$adopt_args" "$adopt_request" | mcp_value |
  jq -er 'select(.partial == true and .failed_index == 1 and (.committed | length) == 1) |
    .committed[0] | select(.path == "import.md") | .id | select(startswith("n-"))')
mcp shards_note_adopt "$adopt_args" "$adopt_request" true | mcp_value |
  jq -e '.outcome == "partial" and .committed_count == 1' >/dev/null
mcp shards_note_adopt "$adopt_args" "$adopt_request" false true | mcp_value |
  jq -e --arg id "$adopted" '.partial and .committed_count == 1 and .committed[0].id == $id' >/dev/null
grep -Fq -- "$adopted" "$fixture/vault/notes/import.md"
test ! -e "$fixture/vault/notes/missing.md"

mcp shards_scratch_write '{"op":"set","name":"checkpoint","body":"A linked scratch checkpoint"}' |
  mcp_value >/dev/null
mcp shards_scratch_query '{"op":"get","name":"checkpoint"}' | mcp_value |
  jq -e '.body == "A linked scratch checkpoint"' >/dev/null
test -f "$fixture/vault/scratch/bot/checkpoint.md"
test ! -e "$fixture/vault/scratch/owner/checkpoint.md"

task=$(mcp shards_task_create "$(jq -cn --arg p "$project" '{title:"Hub-owned attachment target",project:$p}')" | mcp_value | jq -er .id)
printf '%s\n' 'Asset lives on the linked vault' >"$fixture/attachment.txt"
asset=$(env -i HOME="$fixture/home" XDG_RUNTIME_DIR="$fixture/run" \
  SHARDS_SYNC_TOKEN="$device" SHARDS_CORE_SOCKET="$fixture/core.sock" PATH="$binaries:$PATH" \
  "$binaries/shards" --config "$config" asset add "$fixture/attachment.txt" --owner bot --json |
  jq -er .id)
attachment=$(jq -cn --arg asset "$asset" --arg task "$task" '{asset_id:$asset,target:$task}')
attach_request=0123456789abcdef0123456789abcdef
mcp shards_asset_attach "$attachment" "$attach_request" | mcp_value |
  jq -e --arg asset "$asset" '.asset_id == $asset and .linked == true' >/dev/null
mcp shards_asset_attach "$attachment" "$attach_request" |
  jq -e '.result.content[0].text | fromjson | .kind == "already_dispatched"' >/dev/null
mcp shards_asset_attach "$attachment" "$attach_request" true | mcp_value |
  jq -e '.outcome == "completed"' >/dev/null
test "$(awk -v embed="![[${asset}.txt]]" 'index($0,embed){n++} END{print n+0}' \
  "$fixture/data/vault/tasks/open/$task.md")" = 1
grep -Fq -- "$task" "$fixture/vault/assets/$asset.md"
test ! -e "$fixture/data/vault/assets/$asset.md"
jq -e --arg id "$attach_request" --arg asset "$asset" \
  '.operation_id == $id and .finalized.asset_id == $asset and .finalized.linked == true' \
  "$fixture"/vault/.shards/forward-assets/*.json >/dev/null

memory=$(mcp shards_memory_write "$(jq -cn --arg p "$project" '{op:"create",title:"Private asset parent",scope:"private",project:$p}')" |
  mcp_value | jq -er .id)
mcp shards_project "$(jq -cn --arg p "$project" '{project_id:$p}')" | mcp_value |
  jq -e --arg t "$task" --arg m "$memory" '(.partial != true) and .tasks[0].id == $t and .memories[0].id == $m' >/dev/null
mcp shards_search "$(jq -cn --arg p "$project" '{query:"attachment",project:$p,spaces:["tasks"]}')" | mcp_value |
  jq -e --arg t "$task" '.[0].id == $t' >/dev/null
mcp shards_memory_recall "$(jq -cn --arg p "$project" '{query:"parent",project:$p}')" | mcp_value |
  jq -e --arg m "$memory" '.[0].id == $m' >/dev/null
attachment=$(jq -cn --arg asset "$asset" --arg memory "$memory" '{asset_id:$asset,target:$memory}')
mcp shards_asset_attach "$attachment" fedcba9876543210fedcba9876543210 | mcp_value |
  jq -e --arg asset "$asset" '.asset_id == $asset and .linked == true' >/dev/null
test "$(awk -v embed="![[${asset}.txt]]" 'index($0,embed){n++} END{print n+0}' \
  "$fixture/data/vault/memories/$memory.md")" = 1
grep -Fq -- "$memory" "$fixture/vault/assets/$asset.md"
test ! -e "$fixture/vault/memories/$memory.md"

observer=$(http POST admin/tokens "$admin" \
  '{"agent":"viewer","spaces":["assets"],"access":"read","days":1,"profile":"compact"}' |
  jq -er .token)
agent="$observer" mcp shards_asset_query "$(jq -cn --arg id "$asset" '{op:"get",asset_id:$id}')" | mcp_value |
  jq -e --arg asset "$asset" --arg task "$task" --arg memory "$memory" \
    '.id == $asset and ((.related // []) | index($task) == null and index($memory) == null)' >/dev/null

mcp shards_task_append "$(jq -cn --arg t "$task" --arg n "$project" '{task_id:$t,text:("[["+$n+"]]")}')" |
  mcp_value >/dev/null
mcp shards_note_write "$(jq -cn --arg n "$project" --arg m "$memory" '{op:"append",target:$n,text:("[["+$m+"]]")}')" |
  mcp_value >/dev/null

graph() {
  mcp shards_context "$(jq -cn --arg id "$1" --arg dir "$2" --argjson depth "$3" \
    '{op:"graph",seed_id:$id,direction:$dir,depth:$depth}')" | mcp_value
}

graph "$task" out 1 | jq -e --arg t "$task" --arg n "$project" \
  '.partial == null and [.nodes[].id] == [$t,$n] and .edges == [[$t,$n]]' >/dev/null
graph "$task" out 2 | jq -e --arg t "$task" --arg n "$project" --arg m "$memory" \
  '[.nodes[].id] == [$t,$n,$m] and [.nodes[].space] == ["tasks","notes","memories"] and .edges == [[$t,$n],[$n,$m]]' >/dev/null
graph "$memory" in 2 | jq -e --arg t "$task" --arg n "$project" --arg m "$memory" \
  '[.nodes[].id] == [$m,$n,$t] and .edges == [[$n,$m],[$t,$n]]' >/dev/null
graph live-link-project both 2 | jq -e --arg t "$task" --arg n "$project" --arg m "$memory" \
  '.seed == $n and [.nodes[].id] == [$n,$m,$t] and .edges == [[$n,$m],[$t,$n]]' >/dev/null
mcp shards_context "$(jq -cn --arg t "$task" '{op:"build_context",seed_id:$t,depth:2}')" | mcp_value |
  jq -e --arg t "$task" --arg n "$project" --arg m "$memory" 'map(.id) == [$t,$n,$m]' >/dev/null

graph_viewer=$(http POST admin/tokens "$admin" \
  '{"agent":"viewer","spaces":["tasks","notes","memories"],"access":"read","days":1,"profile":"compact"}' |
  jq -er .token)
agent="$graph_viewer" graph "$task" both 2 | jq -e --arg t "$task" --arg n "$project" --arg m "$memory" \
  '[.nodes[].id] == [$t,$n] and .edges == [[$t,$n]] and (tostring | contains($m) | not)' >/dev/null
task_viewer=$(http POST admin/tokens "$admin" \
  '{"agent":"viewer","spaces":["tasks"],"access":"read","days":1,"profile":"compact"}' |
  jq -er .token)
agent="$task_viewer" graph "$task" both 2 | jq -e --arg t "$task" --arg n "$project" \
  '.partial == null and [.nodes[].id] == [$t] and .edges == [] and (tostring | contains($n) | not)' >/dev/null

# Model lost completion after the device saved the embed. A repair needs this
# device's own receipt, and must leave exactly one embed and both links.
note_request=05210123052101230521012305210123
note_attach=$(jq -cn --arg id "$asset" --arg n "$project" '{asset_id:$id,target:$n}')
mcp shards_asset_attach "$note_attach" "$note_request" | mcp_value >/dev/null
python3 - "$fixture/data/hub.sqlite" "$note_request" <<'PYTHON'
import sqlite3, sys
with sqlite3.connect(sys.argv[1]) as db:
    changed = db.execute("UPDATE forward_verdicts SET status='outcome_unknown' WHERE reference=? AND status='completed'", (sys.argv[2],))
    assert changed.rowcount == 1
PYTHON
mcp shards_asset_attach "$note_attach" "$note_request" false true | mcp_value >/dev/null
test "$(awk -v embed="![[${asset}.txt]]" 'index($0,embed){n++} END{print n+0}' "$note")" = 1
grep -Fq -- "$project" "$fixture/vault/assets/$asset.md"
mcp shards_asset_attach "$note_attach" "$note_request" true | mcp_value |
  jq -e '.outcome == "completed"' >/dev/null

kill "$daemon_pid"
wait "$daemon_pid" || true
daemon_pid=
mcp shards_note_query '{"op":"list"}' |
  jq -e '.result.content[0].text | fromjson | .kind == "vault_unavailable" and .outcome == "not_started"' >/dev/null
graph "$task" out 2 | jq -e --arg t "$task" --arg n "$project" \
  '.partial == true and .missing_spaces == ["notes"] and [.nodes[].id] == [$t] and .edges == [] and (tostring | contains($n) | not)' >/dev/null
graph "$task" out 0 | jq -e --arg t "$task" '.partial == null and [.nodes[].id] == [$t]' >/dev/null
mcp shards_context "$(jq -cn --arg t "$task" '{op:"build_context",seed_id:$t,depth:2}')" | mcp_value |
  jq -e --arg t "$task" '.partial == true and .missing_spaces == ["notes"] and [.result[].id] == [$t]' >/dev/null
mcp shards_context "$(jq -cn --arg n "$project" '{op:"graph",seed_id:$n,depth:2}')" |
  jq -e '.result.content[0].text | fromjson | .kind == "vault_unavailable" and .outcome == "not_started"' >/dev/null
printf '%s\n' 'Live hub and daemon forwarding passed.'
