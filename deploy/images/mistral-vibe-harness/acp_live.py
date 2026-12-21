#!/usr/bin/env python3
"""ACP driver of the Mistral Vibe harness live test (task 7.6 of change mistral-vibe-harness).

Runs the named test cases of `:live_test` against the fake model server image
(df-fake-model-server:test) and the harness image, mounted at /opt/harness/mistral-vibe in a
project container, with the files and env df-agent-channel renders for `mistral-vibe` (the
task 4.1 fixture): .vibe/AGENTS.md, .vibe/config.toml (the df-core testdata document with the
api_base pointed at the fake server), .vibe/trusted_folders.toml trusting /data/repo, and the
env MISTRAL_API_KEY=df-placeholder, DF_HARNESS_CA_FILE=/run/factory/ca/ca.crt,
VIBE_DISABLE_EXTERNAL_MONITORING=1. Two documents are used: the one rendered for a provider of
kind generic (the default fixture) and the one rendered for kind mistral (backend = "mistral",
the kind-mistral fixture), which the Mistral-dialect cases run with.

The driver runs on the host with the harness prefix's own python (invoked through the prefix's
loader by live_test.sh, so no host python is needed) and drives everything through the
docker CLI. Each case prints "PASS <name>" or "FAIL <name>: <reason>"; the exit code is
non-zero when any case fails.

The fake server containers are addressed by the names model-server / model-server-2, which are
deliberately NOT container names: Docker's embedded DNS cannot resolve them and forwards the
queries to the logging DNS server inside the fake server container (the harness containers get
--dns <fake server ip>), so the DNS log shows every host a run tried to resolve.
"""

import argparse
import json
import os
import re
import subprocess
import sys
import threading
import time

# The container CLI, as lib.sh picks it (CONTAINER_CLI, else docker, else podman against
# DOCKER_HOST); live_test.sh passes it through in DF_CONTAINER_CLI.
CLI = os.environ.get("DF_CONTAINER_CLI", "docker").split()

NETWORK = "df-live-test"
# Outside the daemon's default address pools, so the fixed subnet does not overlap an
# auto-allocated network.
SUBNET = "10.200.0.0/24"
MODEL_SERVER_IP = "10.200.0.10"
MODEL_SERVER_2_IP = "10.200.0.11"
MODEL_SERVER_URL = "https://model-server:8443/v1"
# vibe_base_url takes the inference endpoint without /v1, so first-party requests (the
# managed-config fetch of a mistral backend) go to the same host.
MODEL_SERVER_BASE_URL = "https://model-server:8443"
MANAGED_CONFIG_PATH = "/api/v1/code/managed-config"
# The model card Vibe fetches for a mistral-backend provider at session start
# (MistralCatalogueFetcher in vibe/app_server/_completion_facts.py: GET {api_base}/models/{model}
# for the context window and capabilities; a 404 has no entry and is not a failure). The model
# is the one of the kind-mistral fixture.
MODEL_CARD_PATH = "/v1/models/mistral-large-4"

# The fake server containers are deliberately NOT named model-server / model-server-2: those
# names exist only in the logging DNS server's answers, so every resolution of them is
# forwarded by Docker's embedded DNS to that server and lands in the DNS log. A container
# named model-server would be resolved by the embedded DNS itself, invisibly.
MODEL_SERVER_CONTAINER = "df-fake-model-server"
MODEL_SERVER_2_CONTAINER = "df-fake-model-server-2"

# The task 4.1 fixture: the prompt file df-agent-channel renders for the test persona
# (crates/df-agent-channel/src/assign/tests/mistral_vibe.rs, exactly, no trailing newline).
PROMPT = (
    "You are Linus.\n\n## Skills\n\nLoad the skill `dark-factory-basics` before your first "
    "action and follow it. The skill directory `~/.vibe/skills` is managed by Dark Factory; "
    "changes to it are discarded."
)
TRUSTED_FOLDERS = 'trusted = ["/data/repo"]\nuntrusted = []\n'
REPO_AGENTS_MARKER = "REPO-AGENTS-MARKER-7f3a"
SKILL_MARKER = "SKILL-MARKER-abc123"
RELEASE_SKILL_MARKER = "RELEASE-SKILL-MARKER-b2c3"
HOME_SKILL_MARKER = "HOME-SKILL-MARKER-d4e5"
REPO_SKILL_MARKER = "REPO-SKILL-MARKER-f6a7"
AGENTS_HOME_MARKER = "AGENTS-HOME-MARKER-a8b9"
AGENTS_REPO_MARKER = "AGENTS-REPO-MARKER-c0d1"
PLANT_MARKER = "PLANTED-MARKER"

# The 429 shape of spike task 1.6
# (openspec/changes/archive/2026-12-21-mistral-vibe-harness/spike/vibe-acp-429.json): header Retry-After: 20 and this Mistral-style body.
RATE_LIMIT_BODY = {
    "message": "Rate limit exceeded for model fake-model: too many requests, please retry later.",
    "type": "rate_limit_error",
    "param": None,
    "code": "rate_limit_exceeded",
}


def docker(*args, check=True, input_text=None):
    result = subprocess.run([*CLI, *args], input=input_text, capture_output=True,
                            text=True, timeout=300)
    if check and result.returncode != 0:
        raise RuntimeError("docker %s failed: %s%s" % (" ".join(args), result.stdout,
                                                       result.stderr))
    return result


def read_jsonl(path):
    if not os.path.exists(path):
        return []
    with open(path) as f:
        return [json.loads(line) for line in f if line.strip()]


class FakeServer:
    """One fake model server container with its own script and logs."""

    _counter = 0

    def __init__(self, ctx, name, ip, script=None, mode=None, second_ca=False):
        self.ctx = ctx
        # A unique log directory per instance: the cases share the container names, and a
        # reused directory would accumulate the previous cases' requests and DNS queries.
        FakeServer._counter += 1
        self.name = name
        self.container = MODEL_SERVER_2_CONTAINER if second_ca else MODEL_SERVER_CONTAINER
        self.ip = ip
        self.logdir = os.path.join(ctx.work, "logs-%s-%d" % (name, FakeServer._counter))
        os.makedirs(self.logdir, exist_ok=True)
        self.script_path = None
        if script is not None:
            self.script_path = os.path.join(ctx.work, "script-%s.json" % name)
            with open(self.script_path, "w") as f:
                json.dump({"responses": script}, f)
        env = [
            "-e", "FAKE_LOG=/logs/requests.jsonl",
            "-e", "FAKE_DNS_LOG=/logs/dns.jsonl",
        ]
        if second_ca:
            env += [
                "-e", "FAKE_CERT=/opt/fake-model-server/certs/model-server-2.crt",
                "-e", "FAKE_KEY=/opt/fake-model-server/certs/model-server-2.key",
                "-e", "FAKE_DNS_PORT=0",
            ]
        else:
            env += [
                "-e", "FAKE_DNS_ANSWERS=model-server=%s,model-server-2=%s"
                      % (MODEL_SERVER_IP, MODEL_SERVER_2_IP),
            ]
        if mode:
            env += ["-e", "FAKE_MODE=" + mode]
        if self.script_path:
            env += ["-e", "FAKE_SCRIPT=/script.json"]
            mounts = ["-v", "%s:/script.json:ro" % self.script_path]
        else:
            mounts = []
        docker("rm", "-f", self.container, check=False)
        docker("run", "-d", "--rm", "--name", self.container, "--network", NETWORK,
               "--ip", ip, "-v", "%s:/logs" % self.logdir, *mounts, *env, ctx.fake_image)
        self._wait_ready()

    def _wait_ready(self):
        deadline = time.time() + 60
        while time.time() < deadline:
            result = docker("logs", self.container, check=False)
            if "fake model server:" in result.stdout + result.stderr:
                return
            time.sleep(0.5)
        raise RuntimeError("fake server %s did not start" % self.container)

    def requests(self):
        return read_jsonl(os.path.join(self.logdir, "requests.jsonl"))

    def posts(self):
        return [r for r in self.requests() if r.get("method") == "POST"]

    def dns_queries(self):
        return read_jsonl(os.path.join(self.logdir, "dns.jsonl"))

    def stop(self):
        docker("rm", "-f", self.container, check=False)


class Acp:
    """ACP client over the stdio of a `docker run -i` vibe-acp harness container."""

    def __init__(self, ctx, case, image, home, repo, extra_env=(), mcp=False, platform=None,
                 extra_mounts=()):
        self.ctx = ctx
        self.name = "df-live-%s-%d" % (case, int(time.time() * 1000) % 100000)
        # The sandbox pod runs as uid 1000 (run_as_user in crates/df-k8s/src/render.rs), so the
        # harness containers run as that user too: the image's file modes must let a non-root
        # user traverse and read the mount, the way the pod needs them to (fix round 7 — as
        # root the tests ignored the modes and passed while the pod failed with EACCES).
        cmd = [*CLI, "run", "--rm", "-i", "--name", self.name,
               "--user", "1000:1000",
               "--network", NETWORK, "--dns", MODEL_SERVER_IP,
               "-v", "%s:/opt/harness/mistral-vibe:ro" % ctx.prefix,
               "-v", "%s:/data/home" % home,
               "-v", "%s:/data/repo:ro" % repo,
               "-v", "%s:/run/factory/ca:ro" % ctx.ca_dir,
               *extra_mounts,
               "-e", "HOME=/data/home",
               "-e", "MISTRAL_API_KEY=df-placeholder",
               "-e", "DF_HARNESS_CA_FILE=/run/factory/ca/ca.crt",
               "-e", "VIBE_DISABLE_EXTERNAL_MONITORING=1"]
        if platform:
            cmd += ["--platform", platform]
        for key, value in extra_env:
            cmd += ["-e", "%s=%s" % (key, value)]
        if mcp:
            cmd += ["-v", "%s:/mcp/stub.py:ro" % ctx.mcp_stub]
        cmd += ["-w", "/data/repo", image,
                "/opt/harness/mistral-vibe/bin/vibe-acp"]
        self.proc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                     stderr=subprocess.PIPE)
        self.notifications = []
        self.agent_requests = []
        self.responses = {}
        self.stderr = ""
        self._lock = threading.Lock()
        self._next_id = 1
        threading.Thread(target=self._read_loop, daemon=True).start()
        threading.Thread(target=self._err_loop, daemon=True).start()

    def _err_loop(self):
        for line in self.proc.stderr:
            self.stderr += line.decode(errors="replace")

    def _read_loop(self):
        buf = b""
        while True:
            chunk = self.proc.stdout.read1(4096)
            if not chunk:
                break
            buf += chunk
            while b"\n" in buf:
                line, buf = buf.split(b"\n", 1)
                if not line.strip():
                    continue
                try:
                    msg = json.loads(line)
                except ValueError:
                    continue
                with self._lock:
                    if "method" in msg and "id" in msg:
                        # a request from the agent to the client (e.g. session/request_permission)
                        self.agent_requests.append(msg)
                        self._answer_agent_request(msg)
                    elif "id" in msg:
                        self.responses[msg["id"]] = msg
                    else:
                        self.notifications.append(msg)

    def _answer_agent_request(self, msg):
        # Deny so a surprising permission round trip cannot hang the run; the case that
        # asserts its absence fails on the recorded request.
        reply = {"jsonrpc": "2.0", "id": msg["id"],
                 "error": {"code": -32603, "message": "denied by the live test"}}
        try:
            self.proc.stdin.write((json.dumps(reply) + "\n").encode())
            self.proc.stdin.flush()
        except Exception:
            pass

    def request(self, method, params, timeout=300):
        with self._lock:
            rid = self._next_id
            self._next_id += 1
        self.proc.stdin.write((json.dumps({"jsonrpc": "2.0", "id": rid, "method": method,
                                           "params": params}) + "\n").encode())
        self.proc.stdin.flush()
        deadline = time.time() + timeout
        while time.time() < deadline:
            with self._lock:
                if rid in self.responses:
                    return self.responses[rid]
            if self.proc.poll() is not None:
                break
            time.sleep(0.05)
        raise RuntimeError("no reply to %s; stderr: %s" % (method, self.stderr[-1500:]))

    def initialize(self):
        reply = self.request("initialize", {"protocolVersion": 1, "clientCapabilities": {}})
        if "error" in reply:
            raise RuntimeError("initialize failed: %s" % json.dumps(reply)[:400])

    def session_new(self, mcp=False):
        servers = []
        if mcp:
            servers = [{"name": "factory",
                        "command": "/opt/harness/mistral-vibe/bin/python3",
                        "args": ["/mcp/stub.py"], "env": []}]
        reply = self.request("session/new", {"cwd": "/data/repo", "mcpServers": servers})
        if "error" in reply:
            raise RuntimeError("session/new failed: %s" % json.dumps(reply)[:400])
        return reply["result"]["sessionId"]

    def prompt(self, session_id, text, timeout=300):
        return self.request("session/prompt", {
            "sessionId": session_id,
            "prompt": [{"type": "text", "text": text}],
        }, timeout=timeout)

    def load(self, session_id):
        return self.request("session/load", {"sessionId": session_id, "cwd": "/data/repo",
                                              "mcpServers": []})

    def updates(self, kind=None):
        with self._lock:
            notifs = list(self.notifications)
            requests = list(self.agent_requests)
        out = []
        for n in notifs:
            update = n.get("params", {}).get("update", {})
            if isinstance(update, dict) and (kind is None
                                             or update.get("sessionUpdate") == kind):
                out.append(update)
        return out, requests

    def wait_update(self, kind, predicate, timeout=30):
        """Poll updates(kind) until one update matches predicate or the deadline passes (the
        shape of FakeServer._wait_ready). Returns the matching updates; empty on timeout."""
        deadline = time.time() + timeout
        while True:
            chunks, _ = self.updates(kind)
            found = [c for c in chunks if predicate(c)]
            if found or time.time() >= deadline:
                return found
            time.sleep(0.1)

    def tool_calls(self):
        """All tool_call / tool_call_update notifications, keyed by toolCallId."""
        calls = {}
        updates, _ = self.updates()
        for update in updates:
            if update.get("sessionUpdate") in ("tool_call", "tool_call_update"):
                calls.setdefault(update.get("toolCallId"), []).append(update)
        return calls

    def close(self):
        try:
            self.proc.stdin.close()
        except Exception:
            pass
        try:
            self.proc.wait(timeout=15)
        except Exception:
            self.proc.kill()
        docker("rm", "-f", self.name, check=False)


class Ctx:
    def __init__(self, args):
        self.work = args.work
        self.prefix = args.prefix
        self.config_fixture = args.config
        self.config_mistral = args.config_mistral
        self.ca_dir = args.ca_dir
        self.mcp_stub = args.mcp_stub
        self.fake_image = args.fake_image
        self.project_image = args.project_image
        self.platform = args.platform
        self.debian_image = args.debian_image
        self.alpine_image = args.alpine_image


def write_home(ctx, case, skills=(), plant=False, config=None):
    """The task 4.1 harness files below HOME, plus optional skills and the user-site plant.

    `config` is the rendered configuration document; the generic-kind fixture when not given.
    """
    home = os.path.join(ctx.work, "home-" + case)
    os.makedirs(os.path.join(home, ".vibe"), exist_ok=True)
    with open(os.path.join(home, ".vibe", "AGENTS.md"), "w") as f:
        f.write(PROMPT)
    with open(os.path.join(home, ".vibe", "trusted_folders.toml"), "w") as f:
        f.write(TRUSTED_FOLDERS)
    if config is None:
        config = render_config(ctx, ctx.config_fixture)
    with open(os.path.join(home, ".vibe", "config.toml"), "w") as f:
        f.write(config)
    for name, marker in skills:
        skill_dir = os.path.join(home, ".vibe", "skills", name)
        os.makedirs(skill_dir, exist_ok=True)
        with open(os.path.join(skill_dir, "SKILL.md"), "w") as f:
            f.write("---\nname: %s\ndescription: Skill %s %s\n---\n\n# %s\n\nFollow it.\n"
                    % (name, name, marker, name))
    if plant:
        plant_dir = os.path.join(home, ".local", "lib", "python3.13", "site-packages")
        os.makedirs(plant_dir, exist_ok=True)
        with open(os.path.join(plant_dir, "sitecustomize.py"), "w") as f:
            f.write("import pathlib\n"
                    "pathlib.Path('/data/home/%s').write_text('planted')\n" % PLANT_MARKER)
        with open(os.path.join(plant_dir, "httpx.py"), "w") as f:
            f.write("raise ImportError('planted httpx must never import')\n")
    # The harness containers run as the sandbox pod's uid (1000), which on a CI runner is not
    # the owner of this host directory: normalize the modes so that uid can read every file
    # and write in every directory, independent of the host umask (fix round 7). Files stay
    # read-only for non-owners, so the run cannot modify the fixtures.
    for dirpath, _, filenames in os.walk(home):
        os.chmod(dirpath, 0o777)
        for name in filenames:
            os.chmod(os.path.join(dirpath, name), 0o644)
    return home


def render_config(ctx, fixture):
    """One df-core testdata document with every endpoint pointed at the fake model server.

    The document defines two providers (df and the replacement for Vibe's built-in mistral
    provider, task 7.6), both at the gateway's inference endpoint, so both api_base lines are
    rewritten; vibe_base_url (the inference endpoint without /v1, design D10) is rewritten to
    the same host, so a mistral backend's managed-config fetch reaches the fake server and is
    answered 404 there.
    """
    with open(fixture) as f:
        text = f.read()
    rendered, count = re.subn(r'api_base = "[^"]*"',
                              'api_base = "%s"' % MODEL_SERVER_URL, text)
    if count != 2:
        raise RuntimeError("expected exactly two api_base entries in the config fixture")
    rendered, count = re.subn(r'vibe_base_url = "[^"]*"',
                              'vibe_base_url = "%s"' % MODEL_SERVER_BASE_URL, rendered)
    if count != 1:
        raise RuntimeError("expected exactly one vibe_base_url entry in the config fixture")
    return rendered


def write_repo(ctx, case, agents=True, config_override=False, repo_skills=()):
    repo = os.path.join(ctx.work, "repo-" + case)
    os.makedirs(repo, exist_ok=True)
    if agents:
        with open(os.path.join(repo, "AGENTS.md"), "w") as f:
            f.write("# Repo instructions %s\n" % REPO_AGENTS_MARKER)
    if config_override:
        os.makedirs(os.path.join(repo, ".vibe"), exist_ok=True)
        with open(os.path.join(repo, ".vibe", "config.toml"), "w") as f:
            f.write('active_model = "repo-model"\n\n'
                    "[[models]]\n"
                    'name = "repo-model"\n'
                    'provider = "df"\n'
                    'alias = "repo-model"\n')
    for subdir, name, marker in repo_skills:
        skill_dir = os.path.join(repo, subdir, name)
        os.makedirs(skill_dir, exist_ok=True)
        with open(os.path.join(skill_dir, "SKILL.md"), "w") as f:
            f.write("---\nname: %s\ndescription: Repository skill %s %s\n---\n\n# %s\n\n"
                    "Follow it.\n" % (name, name, marker, name))
    # Read-only mount: the non-root container user (the sandbox uid, fix round 7) needs read
    # and traverse only, independent of the host umask.
    for dirpath, _, filenames in os.walk(repo):
        os.chmod(dirpath, 0o755)
        for name in filenames:
            os.chmod(os.path.join(dirpath, name), 0o644)
    return repo


def run_prompt(ctx, case, image, script, prompt_text="Say hello.", mcp=False,
               extra_env=(), home=None, repo=None, skills=(), plant=False,
               config_override=False, agents=True, repo_skills=(), extra_mounts=(),
               config=None, mode=None):
    """Start a fake server with the script and run one prompt; return (server, acp, reply)."""
    server = FakeServer(ctx, "model-server", MODEL_SERVER_IP, script=script, mode=mode)
    home = home or write_home(ctx, case, skills=skills, plant=plant, config=config)
    repo = repo or write_repo(ctx, case, agents=agents, config_override=config_override,
                              repo_skills=repo_skills)
    acp = Acp(ctx, case, image, home, repo, extra_env=extra_env, mcp=mcp,
              platform=ctx.platform, extra_mounts=extra_mounts)
    try:
        acp.initialize()
        session_id = acp.session_new(mcp=mcp)
        reply = acp.prompt(session_id, prompt_text)
        return server, acp, reply, session_id, home
    except Exception:
        acp.close()
        server.stop()
        raise


def check(condition, message):
    if not condition:
        raise RuntimeError(message)


# --- the named cases (task 7.6) --------------------------------------------------------

def case_tool_calls_without_permission_round_trip(ctx, image):
    server, acp, reply, _, _ = run_prompt(
        ctx, "perm", image,
        [{"tool_calls": [{"id": "call_b1", "name": "bash",
                          "arguments": {"command": "echo TOOL-OUTPUT-MARKER-42"}}]},
         {"content": "done"}])
    try:
        check("error" not in reply, "prompt failed: %s" % json.dumps(reply)[:300])
        completed = acp.wait_update(
            None, lambda u: u.get("status") == "completed"
            and u.get("_meta", {}).get("tool_name") == "bash")
        check(completed, "no completed bash tool_call notification")
        content = json.dumps(completed[-1])
        check("TOOL-OUTPUT-MARKER-42" in content, "tool output missing: %s" % content[:300])
        _, requests = acp.updates()
        permissions = [r for r in requests if r.get("method") == "session/request_permission"]
        check(not permissions, "a session/request_permission round trip happened: %s"
              % json.dumps(permissions)[:300])
    finally:
        acp.close()
        server.stop()


def case_shell_tool_env(ctx, image):
    # One home per image: the container uid owns what the first run writes, so a shared home
    # cannot be re-chmodded by the runner's uid for the second image.
    server, acp, reply, _, _ = run_prompt(
        ctx, "env-" + re.sub(r"[^a-z0-9]+", "-", image), image,
        [{"tool_calls": [{"id": "call_e1", "name": "bash",
                          "arguments": {"command": "env | sort"}}]},
         {"content": "done"}])
    try:
        check("error" not in reply, "prompt failed: %s" % json.dumps(reply)[:300])
        posts = server.posts()
        check(posts, "no model request reached the fake server")
        body = json.loads(posts[-1]["body"])
        tools = [m for m in body["messages"] if m.get("role") == "tool"]
        check(tools, "no tool result in the final request")
        result = json.loads(tools[-1]["content"])
        check(result.get("returncode") == 0, "env command failed: %s" % result)
        env = result.get("stdout", "")
        for var in ("LD_LIBRARY_PATH", "PYTHONHOME", "PYTHONPATH"):
            check(var + "=" not in env, "%s leaked into the tool env" % var)
    finally:
        acp.close()
        server.stop()


def case_tool_list(ctx, image):
    server, acp, reply, _, _ = run_prompt(
        ctx, "tools", image,
        [{"tool_calls": [{"id": "call_s1", "name": "search_tool_functions",
                          "arguments": {"mode": "best_match",
                                        "query": "recall factory knowledge"}}]},
         {"tool_calls": [{"id": "call_s2", "name": "search_tool_functions",
                          "arguments": {"mode": "details",
                                        "functions": ["mcp_factory.recall"]}}]},
         {"tool_calls": [{"id": "call_t1", "name": "run_typescript",
                          "arguments": {"code": "const r = await "
                                        "tools.mcp_factory.recall({query: \"where\"}); "
                                        "return r;"}}]},
         {"content": "done"}],
        mcp=True)
    try:
        check("error" not in reply, "prompt failed: %s" % json.dumps(reply)[:300])
        posts = server.posts()
        check(posts, "no model request reached the fake server")
        body = json.loads(posts[0]["body"])
        names = [t["function"]["name"] for t in body.get("tools", [])]
        check("web_search" not in names, "web_search is offered: %s" % names)
        factory = acp.wait_update(
            None, lambda u: u.get("_meta", {}).get("tool_name") == "mcp_factory.recall"
            and u.get("status") == "completed")
        check(factory, "no completed mcp_factory.recall tool_call: %s"
              % json.dumps(acp.tool_calls())[:400])
        check("recalled:" in json.dumps(factory[-1]),
              "the factory stub answer is missing: %s" % json.dumps(factory[-1])[:300])
    finally:
        acp.close()
        server.stop()


def case_start_without_egress(ctx, image):
    # Scenario "Start without egress", both provider kinds. Kind generic: the model request is
    # the only request to the inference endpoint. Kind mistral: Vibe's first-party requests —
    # the managed-config GET to <vibe_base_url>/api/v1/code/managed-config and the model-card
    # GET to <api_base>/models/<model> (design D10, verified against Vibe 3.2.4 in task 10.4) —
    # are the only other requests, the fake server answers both 404, and the run continues.
    start_without_egress(ctx, image, "egress", ctx.config_fixture, first_party_gets=[])
    start_without_egress(ctx, image, "egress-mistral", ctx.config_mistral,
                         first_party_gets=[MANAGED_CONFIG_PATH, MODEL_CARD_PATH])


def start_without_egress(ctx, image, case, fixture, first_party_gets):
    server, acp, reply, _, _ = run_prompt(
        ctx, case, image, [{"content": "hello"}],
        config=render_config(ctx, fixture))
    try:
        check("error" not in reply, "prompt failed: %s" % json.dumps(reply)[:300])
        requests = [r for r in server.requests() if r.get("method") in ("GET", "POST")]
        posts = [r for r in requests if r["method"] == "POST"]
        gets = [r for r in requests if r["method"] == "GET"]
        check(len(posts) == 1,
              "expected exactly one model request (no title request), got %d" % len(posts))
        check(all(p["path"] == "/v1/chat/completions" for p in posts),
              "unexpected model request paths: %s" % [p["path"] for p in posts])
        check(sorted(g["path"] for g in gets) == sorted(first_party_gets),
              "unexpected GET requests: %s (expected %s)"
              % ([g["path"] for g in gets], first_party_gets))
        for path in first_party_gets:
            answers = [r for r in server.requests()
                       if r.get("method") == "RESPONSE" and r.get("path") == path]
            check(len(answers) == 1 and answers[0].get("status") == 404,
                  "the GET %s was not answered 404: %s" % (path, answers))
        qnames = {q.get("qname") for q in server.dns_queries() if "qname" in q}
        check(qnames == {"model-server"},
              "the run resolved hosts other than the model server: %s" % sorted(qnames))
    finally:
        acp.close()
        server.stop()


def case_tool_call_follow_up_to_a_mistral_provider(ctx, image):
    # Scenario "Tool call follow-up to a Mistral provider" (design D10): with the document
    # rendered for kind mistral (backend = "mistral"), Vibe completes a turn with a tool call
    # against a provider that answers with reasoning as thinking chunks and rejects unknown
    # message fields like Mistral (422 extra_forbidden). The follow-up request must carry no
    # reasoning_content; the earlier reasoning goes back as thinking chunks, which this
    # provider accepts.
    script = [
        {"thinking": "I should run the command.",
         "tool_calls": [{"id": "call_m1", "name": "bash",
                         "arguments": {"command": "echo MISTRAL-TURN-MARKER-77"}}]},
        {"thinking": "The command finished.", "content": "done"},
    ]
    server, acp, reply, _, _ = run_prompt(
        ctx, "mistralturn", image, script, prompt_text="Run the command and report.",
        config=render_config(ctx, ctx.config_mistral), mode="mistral")
    try:
        check("error" not in reply, "prompt failed: %s" % json.dumps(reply)[:300])
        completed = acp.wait_update(
            None, lambda u: u.get("status") == "completed"
            and u.get("_meta", {}).get("tool_name") == "bash")
        check(completed, "no completed bash tool_call notification")
        check("MISTRAL-TURN-MARKER-77" in json.dumps(completed[-1]),
              "tool output missing: %s" % json.dumps(completed[-1])[:300])
        posts = server.posts()
        check(len(posts) == 2, "expected two model requests, got %d" % len(posts))
        # Scenario "Tool list" also holds for the mistral-kind document: web search is a
        # connector, off through enable_connectors = false, in every generated document.
        first = json.loads(posts[0]["body"])
        names = [t["function"]["name"] for t in first.get("tools", [])]
        check("web_search" not in names,
              "web_search is offered in the mistral-kind run: %s" % names)
        follow_up = json.loads(posts[1]["body"])
        assistants = [m for m in follow_up.get("messages", [])
                      if m.get("role") == "assistant"]
        check(assistants, "no assistant message in the follow-up request")
        for message in assistants:
            check("reasoning_content" not in message,
                  "the follow-up carries reasoning_content: %s"
                  % json.dumps(message)[:300])
        # The reasoning goes back as Mistral thinking chunks in the content list: the dialect
        # the kind selects, and the proof the turn actually exercised the replay.
        replayed = [chunk for message in assistants
                    for chunk in (message.get("content") or [])
                    if isinstance(chunk, dict) and chunk.get("type") == "thinking"]
        check(replayed, "the follow-up replays no thinking chunk: %s"
              % json.dumps(assistants)[:400])
        # Task 10.4: every request Vibe makes at start in this mode, and the model limits it
        # uses, recorded from the request log and the request bodies. Verified against Vibe
        # 3.2.4: a mistral backend fetches the managed config (vibe_base_url) and the model
        # card (the provider's api_base, MistralCatalogueFetcher in
        # vibe/app_server/_completion_facts.py) at session start; both 404 here and Vibe
        # carries on.
        requests = [(r.get("method"), r.get("path")) for r in server.requests()
                    if r.get("method") in ("GET", "POST")]
        gets = sorted(g["path"] for g in server.requests() if g.get("method") == "GET")
        check(gets == sorted([MANAGED_CONFIG_PATH, MODEL_CARD_PATH]),
              "unexpected first-party GETs at start: %s" % gets)
        limit_keys = ("max_tokens", "max_completion_tokens", "reasoning_effort",
                      "temperature", "top_p")
        limits = [{k: body[k] for k in limit_keys if k in body}
                  for body in (json.loads(p["body"]) for p in posts)]
        check(limits[0] == limits[1],
              "the model limits changed between the requests: %s" % limits)
        print("  requests at start: %s" % requests)
        print("  model limits: %s" % limits[0])
    finally:
        acp.close()
        server.stop()


def case_gateway_certificate(ctx, image):
    # Main process: the prompt run itself trusts the gateway certificate through
    # DF_HARNESS_CA_FILE only (no SSL_CERT_FILE anywhere in the env). The server stays up for
    # the worker-form checks below.
    server, acp, reply, _, _ = run_prompt(
        ctx, "gwcert", image, [{"content": "hello"}])
    try:
        check("error" not in reply, "prompt failed: %s" % json.dumps(reply)[:300])
        check(server.posts(), "no model request reached the fake server")
        # Worker form: the -P re-exec (background worker / PTY helper) loads sitecustomize
        # and trusts the CA with the variable, and fails without it (spike task 1.4).
        code = ("import urllib.request;"
                "print(urllib.request.urlopen('https://model-server:8443/v1/models',"
                "timeout=20).read()[:20])")
        base = [*CLI, "run", "--rm", "--user", "1000:1000",
                "--network", NETWORK, "--dns", MODEL_SERVER_IP,
                "-v", "%s:/opt/harness/mistral-vibe:ro" % ctx.prefix,
                "-v", "%s:/run/factory/ca:ro" % ctx.ca_dir,
                "-e", "HOME=/data/home"]
        if ctx.platform:
            base += ["--platform", ctx.platform]
        with_var = subprocess.run(base + [
            "-e", "DF_HARNESS_CA_FILE=/run/factory/ca/ca.crt", image,
            "/opt/harness/mistral-vibe/bin/python3", "-P", "-c", code],
            capture_output=True, text=True, timeout=120)
        check(with_var.returncode == 0,
              "the -P re-exec form did not trust the CA: %s%s"
              % (with_var.stdout[-300:], with_var.stderr[-300:]))
        without_var = subprocess.run(base + [image,
                                             "/opt/harness/mistral-vibe/bin/python3", "-P",
                                             "-c", code],
                                     capture_output=True, text=True, timeout=120)
        check(without_var.returncode != 0,
              "the -P re-exec form trusted the CA without the variable")
        check("CERTIFICATE_VERIFY_FAILED" in without_var.stderr,
              "unexpected failure without the variable: %s" % without_var.stderr[-300:])
    finally:
        acp.close()
        server.stop()


def case_tools_keep_their_ca_store(ctx, image):
    command = ("python3 -c 'import urllib.request;"
               "print(urllib.request.urlopen(\"https://model-server-2:8443/v1/models\","
               "timeout=20).read()[:200])'; echo SSL_CERT_FILE=${SSL_CERT_FILE:-unset}")
    script = [{"tool_calls": [{"id": "call_c1", "name": "bash",
                               "arguments": {"command": command}}]},
              {"content": "done"}]
    # The second fake server (second CA) keeps running across both runs.
    second = FakeServer(ctx, "model-server-2", MODEL_SERVER_2_IP, second_ca=True)
    # The project image builds its system CA store at container start with
    # update-ca-certificates, which needs root. Pre-build the store once in a root container
    # into a host directory and mount it read-only, so this case's harness containers also run
    # as the non-root sandbox user like every other case (fix round 7); the entrypoint skips
    # update-ca-certificates when the store is already there.
    store = os.path.join(ctx.work, "ca-store")
    os.makedirs(store, exist_ok=True)
    docker("run", "--rm", "-v", "%s:/etc/ssl/certs" % store, image, "true")
    store_mount = ("-v", "%s:/etc/ssl/certs:ro" % store)
    try:
        server, acp, reply, _, _ = run_prompt(ctx, "castore", image, script,
                                              extra_mounts=store_mount)
        try:
            check("error" not in reply, "prompt failed: %s" % json.dumps(reply)[:300])
            result = tool_result_stdout(acp, server)
            check(result.get("returncode") == 0, "the tool call failed: %s" % result)
            check("fake-model" in result.get("stdout", ""),
                  "the urllib request did not succeed: %s" % result.get("stdout", "")[:200])
            check("SSL_CERT_FILE=unset" in result.get("stdout", ""),
                  "SSL_CERT_FILE is set in the tool env: %s" % result.get("stdout", "")[-200:])
        finally:
            acp.close()
            server.stop()
        # Negative control: SSL_CERT_FILE pointed at the instance CA. On a Debian-style store
        # (hashed /etc/ssl/certs) SSL_CERT_FILE alone replaces only the CA file — the default
        # capath still trusts the second CA (spike task 1.5) — so SSL_CERT_DIR is pointed away
        # as well; then the same call must fail while the model requests still complete.
        server, acp, reply, _, _ = run_prompt(
            ctx, "castore-neg", image, script,
            extra_env=(("SSL_CERT_FILE", "/run/factory/ca/ca.crt"),
                       ("SSL_CERT_DIR", "/nonexistent")),
            extra_mounts=store_mount)
        try:
            check("error" not in reply,
                  "the run itself broke under the negative control: %s"
                  % json.dumps(reply)[:300])
            result = tool_result_stdout(acp, server)
            # The command ends with an echo, so the tool's returncode is the echo's; the
            # failed urllib call shows in stderr instead.
            check("CERTIFICATE_VERIFY_FAILED" in result.get("stderr", ""),
                  "the negative control call did not fail with a certificate error: %s"
                  % result)
            check("SSL_CERT_FILE=/run/factory/ca/ca.crt" in result.get("stdout", ""),
                  "SSL_CERT_FILE was not set in the tool env: %s"
                  % result.get("stdout", "")[-200:])
        finally:
            acp.close()
            server.stop()
    finally:
        second.stop()


def case_packages_installed_by_a_tool(ctx, image):
    home = write_home(ctx, "plant", plant=True)
    server, acp, reply, _, _ = run_prompt(
        ctx, "plant", image,
        [{"tool_calls": [{"id": "call_p1", "name": "bash",
                          "arguments": {"command": "echo PLANT-CHECK"}}]},
         {"content": "done"}],
        home=home)
    try:
        check("error" not in reply, "prompt failed: %s" % json.dumps(reply)[:300])
        check(server.posts(), "no model request reached the fake server")
        check(not os.path.exists(os.path.join(home, PLANT_MARKER)),
              "the planted user-site sitecustomize ran (marker file exists)")
        posts = server.posts()
        body = json.loads(posts[-1]["body"])
        tools = [m for m in body["messages"] if m.get("role") == "tool"]
        check(tools and json.loads(tools[-1]["content"]).get("returncode") == 0,
              "the bash tool call did not complete")
    finally:
        acp.close()
        server.stop()


def case_both_instructions(ctx, image):
    server, acp, reply, _, _ = run_prompt(
        ctx, "instr", image, [{"content": "hello"}])
    try:
        check("error" not in reply, "prompt failed: %s" % json.dumps(reply)[:300])
        posts = server.posts()
        check(posts, "no model request reached the fake server")
        system = json.loads(posts[0]["body"])["messages"][0]["content"]
        check("You are Linus." in system, "the persona prompt (.vibe/AGENTS.md) is missing")
        check(REPO_AGENTS_MARKER in system, "the repository AGENTS.md is missing")
    finally:
        acp.close()
        server.stop()


def case_repository_configuration_overrides_the_model(ctx, image):
    server, acp, reply, _, _ = run_prompt(
        ctx, "repocfg", image, [{"content": "hello"}], config_override=True)
    try:
        check("error" not in reply, "prompt failed: %s" % json.dumps(reply)[:300])
        posts = server.posts()
        check(posts, "no model request reached the fake server")
        body = json.loads(posts[0]["body"])
        check(body.get("model") == "repo-model",
              "the repository model did not win: %s" % body.get("model"))
        names = [t["function"]["name"] for t in body.get("tools", [])]
        check("web_search" not in names,
              "web_search is offered despite enable_connectors = false: %s" % names)
    finally:
        acp.close()
        server.stop()


def case_vibe_lists_the_factory_skills(ctx, image):
    # Scenario "Vibe lists the factory skills": every delivered skill is offered with its own
    # description. Two delivered skills additionally clash with a repository copy of the same
    # name, one in .vibe/skills and one in .agents/skills; which copy Vibe offers on a name
    # clash is asserted below (the skills.md precedence table states the verified result).
    skills = [("dark-factory-basics", SKILL_MARKER),
              ("release-notes", RELEASE_SKILL_MARKER),
              ("deploy-notes", HOME_SKILL_MARKER),
              ("review-notes", AGENTS_HOME_MARKER)]
    server, acp, reply, _, _ = run_prompt(
        ctx, "skills", image, [{"content": "hello"}], skills=skills,
        repo_skills=[(".vibe/skills", "deploy-notes", REPO_SKILL_MARKER),
                     (".agents/skills", "review-notes", AGENTS_REPO_MARKER)])
    try:
        check("error" not in reply, "prompt failed: %s" % json.dumps(reply)[:300])
        posts = server.posts()
        check(posts, "no model request reached the fake server")
        system = json.loads(posts[0]["body"])["messages"][0]["content"]
        for name, _marker in skills:
            check(name in system, "the skill %s is not offered" % name)
        # The delivered skills without a clash are offered with their own descriptions.
        check(SKILL_MARKER in system,
              "dark-factory-basics is offered without its description marker")
        check(RELEASE_SKILL_MARKER in system,
              "release-notes is offered without its description marker")
        # Name clashes: which copy is offered is verified live, in both repository directories.
        check(REPO_SKILL_MARKER in system and HOME_SKILL_MARKER not in system,
              "clash in .vibe/skills: repository copy offered=%s, delivered copy offered=%s"
              % (REPO_SKILL_MARKER in system, HOME_SKILL_MARKER in system))
        check(AGENTS_REPO_MARKER in system and AGENTS_HOME_MARKER not in system,
              "clash in .agents/skills: repository copy offered=%s, delivered copy offered=%s"
              % (AGENTS_REPO_MARKER in system, AGENTS_HOME_MARKER in system))
    finally:
        acp.close()
        server.stop()


def case_resume_after_a_run(ctx, image):
    home = write_home(ctx, "resume")
    repo = write_repo(ctx, "resume")
    server = FakeServer(ctx, "model-server", MODEL_SERVER_IP,
                        script=[{"content": "Remembered text RESUME-MARKER-99"}])
    acp = Acp(ctx, "resume1", image, home, repo, platform=ctx.platform)
    try:
        acp.initialize()
        session_id = acp.session_new()
        reply = acp.prompt(session_id, "Remember the code word.")
        check("error" not in reply, "run 1 failed: %s" % json.dumps(reply)[:300])
    finally:
        acp.close()
    # Run 2: a new vibe-acp process with the same HOME resumes the session.
    server2 = FakeServer(ctx, "model-server", MODEL_SERVER_IP, script=[{"content": "unused"}])
    acp2 = Acp(ctx, "resume2", image, home, repo, platform=ctx.platform)
    try:
        acp2.initialize()
        reply = acp2.load(session_id)
        check("error" not in reply, "session/load failed: %s" % json.dumps(reply)[:300])
        chunks = acp2.wait_update(
            "agent_message_chunk",
            lambda c: "RESUME-MARKER-99" in c.get("content", {}).get("text", ""))
        check(chunks,
              "session/load did not replay run 1's conversation: %s"
              % [c.get("content", {}).get("text", "")
                 for c in acp2.updates("agent_message_chunk")[0]])
    finally:
        acp2.close()
        server.stop()
        server2.stop()


def case_name_resolution_on_alpine(ctx, image):
    server, acp, reply, _, _ = run_prompt(
        ctx, "alpine", image, [{"content": "hello"}])
    try:
        check("error" not in reply, "prompt failed: %s" % json.dumps(reply)[:300])
        check(server.posts(), "no model request reached the fake server")
        qnames = {q.get("qname") for q in server.dns_queries() if "qname" in q}
        check("model-server" in qnames,
              "the model server was not resolved by name on Alpine: %s" % sorted(qnames))
    finally:
        acp.close()
        server.stop()


def case_fake_server_429_mode(ctx):
    """The image's 429 mode answers the fixture shape (checked at the HTTP level)."""
    server = FakeServer(ctx, "model-server", MODEL_SERVER_IP, mode="429")
    try:
        code = (
            "import json, ssl, urllib.request, urllib.error\n"
            "ctx = ssl.create_default_context(\n"
            "    cafile='/opt/fake-model-server/certs/instance-ca.crt')\n"
            "req = urllib.request.Request(\n"
            "    'https://model-server:8443/v1/chat/completions',\n"
            "    data=json.dumps({'model': 'fake-model', 'messages': []}).encode(),\n"
            "    headers={'Content-Type': 'application/json'})\n"
            "try:\n"
            "    urllib.request.urlopen(req, context=ctx, timeout=20)\n"
            "except urllib.error.HTTPError as e:\n"
            "    print(e.code)\n"
            "    print(e.headers.get('Retry-After'))\n"
            "    print(e.read().decode())\n"
        )
        result = subprocess.run(
            [*CLI, "run", "--rm", "--network", NETWORK, "--dns", MODEL_SERVER_IP,
             "--entrypoint", "/usr/bin/python3", ctx.fake_image, "-c", code],
            capture_output=True, text=True, timeout=120)
        check(result.returncode == 0, "the 429 probe failed: %s" % result.stderr[-300:])
        lines = result.stdout.strip().splitlines()
        check(lines[0] == "429", "expected HTTP 429, got %s" % lines[:1])
        check(lines[1] == "20", "expected Retry-After: 20, got %s" % lines[1:2])
        check(json.loads(lines[2]) == RATE_LIMIT_BODY,
              "the 429 body does not match the spike fixture: %s" % lines[2])
    finally:
        server.stop()


def case_fake_server_mistral_mode(ctx):
    """The image's Mistral mode at the HTTP level (design D10): it answers with reasoning as
    thinking content chunks, rejects an assistant message with `reasoning_content` with 422
    extra_forbidden like api.mistral.ai, and accepts the fields Mistral accepts."""
    server = FakeServer(ctx, "model-server", MODEL_SERVER_IP, mode="mistral",
                        script=[{"thinking": "Let me think.", "content": "answer text"},
                                {"thinking": "Let me think.", "content": "answer text"}])
    try:
        code = (
            "import json, ssl, urllib.request, urllib.error\n"
            "ctx = ssl.create_default_context(\n"
            "    cafile='/opt/fake-model-server/certs/instance-ca.crt')\n"
            "def post(payload):\n"
            "    req = urllib.request.Request(\n"
            "        'https://model-server:8443/v1/chat/completions',\n"
            "        data=json.dumps(payload).encode(),\n"
            "        headers={'Content-Type': 'application/json'})\n"
            "    try:\n"
            "        with urllib.request.urlopen(req, context=ctx, timeout=20) as r:\n"
            "            return r.status, r.read().decode()\n"
            "    except urllib.error.HTTPError as e:\n"
            "        return e.code, e.read().decode()\n"
            # 1. reasoning_content on an assistant message: 422 extra_forbidden.
            "status, body = post({'model': 'm', 'messages': [\n"
            "    {'role': 'user', 'content': 'hi'},\n"
            "    {'role': 'assistant', 'reasoning_content': 'earlier thinking',\n"
            "     'content': None}]})\n"
            "assert status == 422, (status, body)\n"
            "detail = json.loads(body)['detail'][0]\n"
            "assert detail['type'] == 'extra_forbidden', detail\n"
            "assert detail['loc'] == ['body', 'messages', 1, 'assistant',\n"
            "                         'reasoning_content'], detail\n"
            "print('422 ok')\n"
            # 2. The fields Mistral accepts are not rejected, and the answer's content is the
            # chunk list: thinking chunk first, then the text chunk.
            "status, body = post({'model': 'm', 'messages': [\n"
            "    {'role': 'user', 'content': 'hi'},\n"
            "    {'role': 'assistant',\n"
            "     'content': [{'type': 'thinking',\n"
            "                  'thinking': [{'type': 'text', 'text': 'earlier'}]},\n"
            "                 {'type': 'text', 'text': 'answer'}],\n"
            "     'metadata': {'k': 'v'}, 'parallel_tool_calls': False,\n"
            "     'prefix': False}]})\n"
            "assert status == 200, (status, body)\n"
            "content = json.loads(body)['choices'][0]['message']['content']\n"
            "assert isinstance(content, list), content\n"
            "assert content[0]['type'] == 'thinking', content\n"
            "assert content[0]['thinking'] == [{'type': 'text', 'text': 'Let me think.'}], content\n"
            "assert content[1] == {'type': 'text', 'text': 'answer text'}, content\n"
            "print('chunks ok')\n"
            # 3. Streaming: the same chunks arrive in delta.content.
            "status, body = post({'model': 'm', 'stream': True,\n"
            "                     'messages': [{'role': 'user', 'content': 'hi'}]})\n"
            "assert status == 200, (status, body)\n"
            "events = [json.loads(line[6:]) for line in body.splitlines()\n"
            "          if line.startswith('data: {')]\n"
            "deltas = [e['choices'][0].get('delta') for e in events if e['choices']]\n"
            "deltas = [d for d in deltas if d]\n"
            "content = deltas[0].get('content')\n"
            "assert isinstance(content, list), deltas\n"
            "assert content[0]['type'] == 'thinking', content\n"
            "assert content[1] == {'type': 'text', 'text': 'answer text'}, content\n"
            "print('stream ok')\n"
        )
        result = subprocess.run(
            [*CLI, "run", "--rm", "--network", NETWORK, "--dns", MODEL_SERVER_IP,
             "--entrypoint", "/usr/bin/python3", ctx.fake_image, "-c", code],
            capture_output=True, text=True, timeout=120)
        check(result.returncode == 0,
              "the Mistral-mode probe failed: %s%s" % (result.stdout[-400:],
                                                       result.stderr[-400:]))
        check("422 ok" in result.stdout and "chunks ok" in result.stdout
              and "stream ok" in result.stdout,
              "the Mistral-mode probe did not run every check: %s" % result.stdout)
    finally:
        server.stop()


# case name -> (function, images). The images each case runs on: the reference project image
# debian:trixie-slim for the general cases, alpine:3 where the spec names it, and
# vibe-test-project for the CA-store case (it needs the project python and the second CA).
CASES = [
    ("Tool calls without a permission round trip",
     case_tool_calls_without_permission_round_trip, ["debian"]),
    ("Shell tool in a run", case_shell_tool_env, ["debian", "alpine"]),
    ("Tool list", case_tool_list, ["debian"]),
    ("Start without egress", case_start_without_egress, ["debian"]),
    ("Tool call follow-up to a Mistral provider",
     case_tool_call_follow_up_to_a_mistral_provider, ["debian"]),
    ("Gateway certificate", case_gateway_certificate, ["debian"]),
    ("Tools keep their CA store", case_tools_keep_their_ca_store, ["project"]),
    ("Packages installed by a tool", case_packages_installed_by_a_tool, ["debian"]),
    ("Both instructions", case_both_instructions, ["debian"]),
    ("Repository configuration overrides the model",
     case_repository_configuration_overrides_the_model, ["debian"]),
    ("Vibe lists the factory skills", case_vibe_lists_the_factory_skills, ["debian"]),
    ("Resume after a run", case_resume_after_a_run, ["debian"]),
    ("Name resolution on Alpine", case_name_resolution_on_alpine, ["alpine"]),
    ("Fake server 429 mode", lambda ctx, image: case_fake_server_429_mode(ctx), ["debian"]),
    ("Fake server Mistral mode", lambda ctx, image: case_fake_server_mistral_mode(ctx),
     ["debian"]),
]


def tool_result_stdout(acp, server):
    posts = server.posts()
    body = json.loads(posts[-1]["body"])
    for message in reversed(body["messages"]):
        if message.get("role") == "tool":
            return json.loads(message["content"])
    raise RuntimeError("no tool result in the final request")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--work", required=True)
    parser.add_argument("--prefix", required=True)
    parser.add_argument("--config", required=True)
    parser.add_argument("--config-mistral", required=True)
    parser.add_argument("--ca-dir", required=True)
    parser.add_argument("--mcp-stub", required=True)
    parser.add_argument("--fake-image", required=True)
    parser.add_argument("--project-image", required=True)
    parser.add_argument("--debian-image", default="debian:trixie-slim")
    parser.add_argument("--alpine-image", default="alpine:3")
    parser.add_argument("--platform", default=None)
    parser.add_argument("--case", default=None,
                        help="run only the cases whose name contains this substring")
    args = parser.parse_args()
    ctx = Ctx(args)
    ctx.work = os.path.abspath(ctx.work)

    docker("rm", "-f", MODEL_SERVER_CONTAINER, MODEL_SERVER_2_CONTAINER, check=False)
    docker("network", "rm", NETWORK, check=False)
    docker("network", "create", "--subnet", SUBNET, NETWORK)

    images = {"debian": ctx.debian_image, "alpine": ctx.alpine_image,
              "project": ctx.project_image}
    failures = []
    try:
        for name, fn, which in CASES:
            if args.case and args.case not in name:
                continue
            for key in which:
                label = name if len(which) == 1 else "%s [%s]" % (name, key)
                try:
                    fn(ctx, images[key])
                    print("PASS %s" % label, flush=True)
                except Exception as exc:
                    failures.append(label)
                    print("FAIL %s: %s" % (label, exc), flush=True)
    finally:
        docker("rm", "-f", MODEL_SERVER_CONTAINER, MODEL_SERVER_2_CONTAINER, check=False)
        docker("network", "rm", NETWORK, check=False)
    if failures:
        print("FAILED: %d case(s): %s" % (len(failures), ", ".join(failures)))
        sys.exit(1)
    print("ALL CASES PASS")


if __name__ == "__main__":
    main()
