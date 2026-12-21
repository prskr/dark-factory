#!/usr/bin/env bash
# The live test of the OpenCode harness image against the fake model server's Mistral mode
# (task 10.5 of change mistral-vibe-harness, design D10): a multi-step tool turn with the
# configuration document rendered for a provider of kind mistral (package @ai-sdk/mistral,
# bundled in the pinned OpenCode binary — nothing is installed at run time) must complete
# against a provider that answers with reasoning as thinking content chunks and rejects an
# assistant message carrying reasoning_content with 422 extra_forbidden, like api.mistral.ai.
#
# Usage: live_test.sh <lib.sh> <jq> <oci layout> <kind-mistral config fixture> <instance ca>
#                      <fake-server load> [--package <npm package>]
#
# --package overrides the provider package of the document (the control run with
# @ai-sdk/openai-compatible); the target runs the fixture as rendered. Needs a container
# socket (DOCKER_HOST=unix://<socket>); the container CLI is chosen in lib.sh. The harness
# container runs as the sandbox uid (1000) with the instance CA only through
# NODE_EXTRA_CA_CERTS, as the opencode profile delivers it, and empty ACP client capabilities,
# as the runtime initializes (crates/factory-agent/src/harness.rs), so OpenCode runs its tools
# itself.
set -euo pipefail

LIB="$1"
# shellcheck disable=SC2034 # JQ_BIN is read by jq() in lib.sh
JQ_BIN="$(realpath "$2")"
# shellcheck disable=SC2034 # LAYOUT is read by extract() in lib.sh
LAYOUT="$3"
CONFIG="$(realpath "$4")"
CA="$(realpath "$5")"
FAKE_LOAD="$(realpath "$6")"
shift 6
PACKAGE=""
if [[ "${1:-}" == "--package" ]]; then
  PACKAGE="$2"
  shift 2
fi
# shellcheck source=deploy/images/lib.sh
source "$LIB"
PROJECT_IMAGE="${PROJECT_IMAGE:-debian:trixie-slim}"
WORK="$(mktemp -d)"
NAME="df-opencode-live-$$"
FAKE_NAME="df-opencode-fake-model-server"
NETWORK="df-opencode-live"
SUBNET="10.201.0.0/24" # outside the daemon's default pools and the Vibe live test's subnet
FAKE_IP="10.201.0.10"
MARKER="OPENCODE-MISTRAL-TURN-MARKER-42"
cleanup() {
  $CLI rm -f "$NAME" "$FAKE_NAME" >/dev/null 2>&1 || true
  $CLI network rm "$NETWORK" >/dev/null 2>&1 || true
  chmod -R u+w "$WORK" 2>/dev/null || true
  rm -rf "$WORK" 2>/dev/null || true
}
trap cleanup EXIT

# Waits until the extended regex `pattern` matches a line of `file`, at most `seconds`
# (the pattern of test.sh).
wait_for() { # <pattern> <file> <seconds>
  local i
  for ((i = 0; i < $3 * 2; i++)); do
    grep -qE "$1" "$2" 2>/dev/null && return 0
    sleep 0.5
  done
  return 1
}

case "$(uname -m)" in
  x86_64) ARCH=amd64 ;;
  aarch64 | arm64) ARCH=arm64 ;;
  *) fail "unsupported host architecture $(uname -m)" ;;
esac
extract "$ARCH" "$WORK/root"
ROOT="$WORK/root"
[[ -x "$ROOT/bin/opencode" ]] || fail "the $ARCH image root is missing bin/opencode"

# The fake model server in Mistral mode with the scripted tool-call turn. The entries match
# on the request shape (`for`), because OpenCode's session-title request (no tools) races the
# turn's requests (tools): the tool call answer for the initial request, the title answer for
# the title request, and the final answer for the follow-up. The tool is OpenCode 2.5.1's
# `shell`.
"$FAKE_LOAD" >/dev/null
FAKE_IMAGE="$($CLI images -q df-fake-model-server:test | sed -n 1p)"
[[ -n "$FAKE_IMAGE" ]] || fail "df-fake-model-server:test did not load"
$CLI pull -q "$PROJECT_IMAGE" >/dev/null # keep the pull out of the waits

mkdir -p "$WORK/logs" "$WORK/home" "$WORK/ca"
cp "$CA" "$WORK/ca/ca.crt"
chmod 0755 "$WORK/ca"
chmod 0644 "$WORK/ca/ca.crt"
chmod 0777 "$WORK/home" # the harness container runs as the sandbox uid (1000)
cat >"$WORK/script.json" <<JSON
{"responses": [
  {"for": "tools", "thinking": "I should run the command.",
   "tool_calls": [{"id": "call_1", "name": "shell",
                   "arguments": {"command": "echo $MARKER"}}]},
  {"for": "no-tools", "content": "Turn title"},
  {"for": "tools", "thinking": "The command finished.", "content": "done"}]}
JSON

# A previous run may have leaked its containers or network (the cleanup trap is best effort).
$CLI rm -f "$NAME" "$FAKE_NAME" >/dev/null 2>&1 || true
$CLI network rm "$NETWORK" >/dev/null 2>&1 || true
$CLI network create --subnet "$SUBNET" "$NETWORK" >/dev/null
# shellcheck disable=SC2086 # CLI may hold arguments (CONTAINER_CLI)
$CLI run -d --rm --name "$FAKE_NAME" --network "$NETWORK" --ip "$FAKE_IP" \
  -v "$WORK/logs:/logs" -v "$WORK/script.json:/script.json:ro" \
  -e FAKE_MODE=mistral -e FAKE_SCRIPT=/script.json \
  -e FAKE_LOG=/logs/requests.jsonl -e FAKE_DNS_LOG=/logs/dns.jsonl \
  -e FAKE_DNS_ANSWERS="model-server=$FAKE_IP" \
  "$FAKE_IMAGE" >/dev/null
ready=0
for ((i = 0; i < 120; i++)); do
  logs="$($CLI logs "$FAKE_NAME" 2>&1 || true)"
  if grep -q "fake model server:" <<<"$logs"; then
    ready=1
    break
  fi
  sleep 0.5
done
[[ "$ready" == "1" ]] \
  || fail "the fake model server did not start: $($CLI logs "$FAKE_NAME" 2>&1 | head -c 400)"

# The document rendered for kind mistral, with the base URL pointed at the fake server.
CONFIG_JSON="$(jq -c '.provider.df.options.baseURL = "https://model-server:8443/v1"' "$CONFIG")"
if [[ -n "$PACKAGE" ]]; then
  CONFIG_JSON="$(jq -c --arg pkg "$PACKAGE" '.provider.df.npm = $pkg' <<<"$CONFIG_JSON")"
fi

FIFO="$WORK/acp.in"
OUT="$WORK/acp.out"
ERR="$WORK/acp.err"
mkfifo "$FIFO"
# shellcheck disable=SC2086 # CLI may hold arguments (CONTAINER_CLI)
$CLI run --rm -i --name "$NAME" --user 1000:1000 --network "$NETWORK" --dns "$FAKE_IP" \
  -v "$ROOT:/opt/harness/opencode:ro" \
  -v "$WORK/home:/data/home" \
  -v "$WORK/ca:/run/factory/ca:ro" \
  -e HOME=/data/home \
  -e OPENCODE_CONFIG_CONTENT="$CONFIG_JSON" \
  -e OPENCODE_DISABLE_MODELS_FETCH=1 \
  -e OPENCODE_DISABLE_AUTOUPDATE=1 \
  -e NODE_EXTRA_CA_CERTS=/run/factory/ca/ca.crt \
  -w /data/home \
  "$PROJECT_IMAGE" /opt/harness/opencode/bin/opencode acp <"$FIFO" >"$OUT" 2>"$ERR" &
exec 3>"$FIFO"

# Answers session/request_permission like the runtime does (approve_permission in
# crates/factory-agent/src/harness.rs): the first allow option, else the first option.
ANSWERED="$WORK/answered"
touch "$ANSWERED"
(
  while true; do
    while IFS= read -r line; do
      case "$line" in
        *session/request_permission*) ;;
        *) continue ;;
      esac
      id="$(jq -r '.id // empty' <<<"$line" 2>/dev/null)"
      [[ -n "$id" ]] || continue
      grep -qx "$id" "$ANSWERED" && continue
      option="$(jq -r '.params.options
        | ((map(select(.kind | startswith("allow"))) | .[0].optionId) // .[0].optionId)
        // empty' <<<"$line" 2>/dev/null)"
      [[ -n "$option" ]] || continue
      jq -c --arg opt "$option" \
        '{jsonrpc: "2.0", id: .id, result: {outcome: {outcome: "selected", optionId: $opt}}}' \
        <<<"$line" >&3
      echo "$id" >>"$ANSWERED"
    done <"$OUT"
    sleep 0.2
  done
) &
RESPONDER=$!

printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{}}}' >&3
wait_for '"id": ?1[,}]' "$OUT" 60 \
  || fail "no initialize reply: $(head -c 1000 "$OUT") stderr: $(head -c 1000 "$ERR")"
printf '%s\n' '{"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":"/data/home","mcpServers":[]}}' >&3
wait_for '"id": ?2[,}]' "$OUT" 120 \
  || fail "no session/new reply: $(head -c 1000 "$OUT") stderr: $(head -c 1000 "$ERR")"
SESSION="$(grep '^{' "$OUT" | jq -r 'select(.id == 2) | .result.sessionId' | sed -n 1p)"
[[ -n "$SESSION" ]] || fail "no sessionId in the session/new reply: $(head -c 1000 "$OUT")"
jq -nc --arg sid "$SESSION" '{jsonrpc: "2.0", id: 3, method: "session/prompt",
  params: {sessionId: $sid, prompt: [{type: "text", text: "Run the command and report."}]}}' >&3
wait_for '"id": ?3[,}]' "$OUT" 240 \
  || fail "no session/prompt reply: $(head -c 1000 "$OUT") stderr: $(head -c 2000 "$ERR")"
REPLY="$(grep '^{' "$OUT" | jq -c 'select(.id == 3)' | sed -n 1p)"
if jq -e '.error' <<<"$REPLY" >/dev/null; then
  fail "session/prompt failed: $(head -c 600 <<<"$REPLY")"
fi
kill "$RESPONDER" 2>/dev/null || true
exec 3>&-

LOG="$WORK/logs/requests.jsonl"
# No request was rejected with 422 (the Mistral-mode server answers extra_forbidden).
REJECTED="$(jq -c 'select(.method == "RESPONSE" and .status == 422)' "$LOG" | wc -l)"
[[ "$REJECTED" == "0" ]] \
  || fail "a request was rejected with 422: $(jq -c 'select(.method == "RESPONSE" and .status == 422)' "$LOG" | sed -n 1p | head -c 400)"
# No assistant message carries reasoning_content: the package speaks the Mistral dialect
# (reasoning as thinking content chunks), which the strict provider accepts.
REASONING="$(jq -s '[.[] | select(.method == "POST") | .body | fromjson
  | .messages[]? | select(.role == "assistant" and has("reasoning_content"))] | length' "$LOG")"
[[ "$REASONING" == "0" ]] || fail "an assistant message carries reasoning_content"
# The turn was multi-step: at least the initial request and the follow-up with the tool result.
POSTS="$(jq -s '[.[] | select(.method == "POST" and .path == "/v1/chat/completions")] | length' "$LOG")"
[[ "$POSTS" -ge 2 ]] || fail "expected a multi-step turn (at least two model requests), got $POSTS"
# The bash tool ran and its result went back in a follow-up request.
jq -se '[.[] | select(.method == "POST") | .body | fromjson
  | .messages[]? | select(.role == "tool") | .content | tostring
  | select(contains("'"$MARKER"'"))] | length > 0' "$LOG" >/dev/null \
  || fail "no tool result with the marker in any model request: $(head -c 600 "$LOG")"
echo "model requests: $POSTS"
echo "follow-up assistant message: $(jq -s -c '[.[] | select(.method == "POST")
  | .body | fromjson | .messages[]? | select(.role == "assistant")][-1]' "$LOG" | head -c 600)"
echo "OK"
