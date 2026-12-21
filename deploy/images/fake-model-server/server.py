#!/usr/bin/env python3
"""Fake OpenAI-compatible model server of the Mistral Vibe live test (task 7.6 of change
mistral-vibe-harness, image deploy/images/fake-model-server).

One container runs three things:

- an HTTPS server (default port 8443) that answers POST /v1/chat/completions with scripted
  answers — assistant text, tool calls (streamed as SSE, because Vibe requests
  ``"stream": true``), or a 429 with ``Retry-After`` and a Mistral-style error body (the shape
  captured in openspec/changes/archive/2026-12-21-mistral-vibe-harness/spike/vibe-acp-429.json)
  — and GET
  /v1/models. Every request and every answer is appended to the request log as one JSON line.
- a DNS server (UDP, default port 53) that answers A queries for the names in
  FAKE_DNS_ANSWERS and refuses everything else, logging every query. A known name asked for
  another record type (AAAA) gets NOERROR with no answers — the normal "the host has no IPv6"
  answer; REFUSED there makes Bun retry the lookup until the run's budget ends (EAI_AGAIN),
  while glibc tolerates it (found by the OpenCode live test, task 10.5). The live test points
  the harness containers at it with ``--dns``; Docker's embedded DNS forwards the names it does
  not know (the test names are deliberately not container names) to this server, so the DNS
  log shows every host the run tried to resolve.
- nothing else: no outbound requests, no storage.

Configuration is entirely through environment variables:

- FAKE_CERT, FAKE_KEY: the TLS certificate and key (default: the model-server pair below
  /opt/fake-model-server/certs, signed by the instance test CA).
- FAKE_PORT: HTTPS port (default 8443).
- FAKE_SCRIPT: JSON file ``{"responses": [...]}``; each chat completion pops the first entry
  that fits the request. An entry is ``{"content": "..."}``, ``{"tool_calls": [{"name": ...,
  "arguments": {...}}]}`` or ``{"mode": "429"}``, and may carry ``"for": "tools"`` (only for a
  request that offers tools) or ``"for": "no-tools"`` — the OpenCode live test uses this to
  answer the session-title request (no tools) apart from the turn's requests (tools), which
  race each other. Entries without ``for`` fit every request. When no entry fits, the server
  answers a final text.
- FAKE_MODE: "429" answers every chat completion with the 429 (script ignored). "mistral"
  answers in Mistral's dialect (design D10 of change mistral-vibe-harness): a scripted
  ``"thinking"`` text becomes a ``thinking`` content chunk ahead of the ``text`` chunk, the
  answer's ``content`` is the list of chunks (in streaming the same chunks arrive in
  ``delta.content``), and a request whose assistant message carries a field Mistral does not
  accept — ``reasoning_content`` — is rejected with 422 ``extra_forbidden``, like
  api.mistral.ai. Fields Mistral accepts (``metadata``, ``parallel_tool_calls``, ``prefix``,
  ``thinking`` chunks) are not rejected.
- FAKE_LOG: request log file (JSON lines); default stdout.
- FAKE_DNS_LOG: DNS query log file (JSON lines); default stdout.
- FAKE_DNS_PORT: UDP port of the DNS server (default 53; 0 disables it).
- FAKE_DNS_ANSWERS: comma-separated ``name=ipv4`` list the DNS server resolves.

Only the Python standard library is used; the interpreter is the image's own python3.
"""

import json
import os
import socket
import ssl
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

CERT_DIR = "/opt/fake-model-server/certs"
PORT = int(os.environ.get("FAKE_PORT", "8443"))
CERT = os.environ.get("FAKE_CERT", CERT_DIR + "/model-server.crt")
KEY = os.environ.get("FAKE_KEY", CERT_DIR + "/model-server.key")
SCRIPT = os.environ.get("FAKE_SCRIPT", "")
MODE = os.environ.get("FAKE_MODE", "")
LOG = os.environ.get("FAKE_LOG", "")
DNS_LOG = os.environ.get("FAKE_DNS_LOG", "")
DNS_PORT = int(os.environ.get("FAKE_DNS_PORT", "53"))
ANSWERS = {}
for _item in os.environ.get("FAKE_DNS_ANSWERS", "").split(","):
    if "=" in _item:
        _name, _ip = _item.split("=", 1)
        ANSWERS[_name.strip().lower()] = _ip.strip()

# The 429 of spike task 1.6
# (openspec/changes/archive/2026-12-21-mistral-vibe-harness/spike/vibe-acp-429.json):
# header Retry-After: 20 and this Mistral-style body.
RATE_LIMIT_BODY = {
    "message": "Rate limit exceeded for model fake-model: too many requests, please retry later.",
    "type": "rate_limit_error",
    "param": None,
    "code": "rate_limit_exceeded",
}

_responses = []
_lock = threading.Lock()

if SCRIPT:
    with open(SCRIPT) as _f:
        _responses = json.load(_f).get("responses", [])


def log_line(path, obj):
    """Append one JSON line to the log file, or to stdout when no file is configured."""
    line = json.dumps(obj) + "\n"
    if path:
        with open(path, "a") as f:
            f.write(line)
    else:
        sys.stdout.write(line)
        sys.stdout.flush()


def next_response(request):
    """Pop the first scripted answer that fits the request; a final text when none fits.

    An entry may carry ``"for": "tools"`` (only for a request that offers tools) or
    ``"for": "no-tools"``; entries without ``for`` fit every request, so a script without
    matchers keeps its positional meaning. The first fitting entry is removed, which lets
    requests that race each other (a session-title request and the turn's requests) get
    their own answers.
    """
    with _lock:
        for index, response in enumerate(_responses):
            fit = response.get("for")
            if fit == "tools" and not (request or {}).get("tools"):
                continue
            if fit == "no-tools" and (request or {}).get("tools"):
                continue
            del _responses[index]
            return response
        return {"content": "script exhausted"}


def mistral_rejection(request):
    """The 422 body Mistral answers with when an assistant message carries a field it does
    not accept (design D10: `reasoning_content`, reproduced against api.mistral.ai), or None.

    Fields Mistral accepts — `metadata`, `parallel_tool_calls`, `prefix`, `thinking` chunks in
    a content list — are not rejected, so the mode accepts what Mistral accepts.
    """
    for index, message in enumerate((request or {}).get("messages") or []):
        if not isinstance(message, dict) or message.get("role") != "assistant":
            continue
        if "reasoning_content" in message:
            return {
                "detail": [{
                    "type": "extra_forbidden",
                    "loc": ["body", "messages", index, "assistant", "reasoning_content"],
                    "msg": "Extra inputs are not permitted",
                    "input": message["reasoning_content"],
                }]
            }
    return None


def mistral_chunks(spec):
    """The content chunks of one scripted answer in Mistral's dialect: the scripted thinking
    as a `thinking` chunk, then the text as a `text` chunk."""
    chunks = []
    if spec.get("thinking"):
        chunks.append({
            "type": "thinking",
            "thinking": [{"type": "text", "text": spec["thinking"]}],
        })
    if spec.get("content"):
        chunks.append({"type": "text", "text": spec["content"]})
    return chunks


def sse_lines(spec, model):
    """The SSE ``data:`` payloads of one scripted answer (Vibe requests stream: true).

    In Mistral mode the answer's content is the list of chunks (thinking first), which arrives
    in ``delta.content`` of the first delta, as api.mistral.ai streams it.
    """
    base = {
        "id": "chatcmpl-%d" % int(time.time()),
        "object": "chat.completion.chunk",
        "created": int(time.time()),
        "model": model,
    }
    content = mistral_chunks(spec) if MODE == "mistral" else spec.get("content", "")
    lines = []
    if "tool_calls" in spec:
        delta = {
            "role": "assistant",
            "content": content if MODE == "mistral" else None,
            "tool_calls": [
                {
                    "index": i,
                    "id": tc.get("id", "call_%d" % i),
                    "type": "function",
                    "function": {
                        "name": tc["name"],
                        "arguments": json.dumps(tc.get("arguments", {})),
                    },
                }
                for i, tc in enumerate(spec["tool_calls"])
            ],
        }
        lines.append({**base, "choices": [{"index": 0, "delta": delta, "finish_reason": None}]})
        lines.append({**base, "choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}]})
    else:
        lines.append({**base, "choices": [{"index": 0, "delta": {
            "role": "assistant", "content": content}, "finish_reason": None}]})
        lines.append({**base, "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]})
    lines.append({**base, "choices": [], "usage": {
        "prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}})
    return lines


def completion(spec, model):
    """The non-streaming chat.completion answer of one scripted entry."""
    message = {"role": "assistant"}
    finish = "stop"
    if "tool_calls" in spec:
        message["content"] = mistral_chunks(spec) if MODE == "mistral" else None
        message["tool_calls"] = [
            {
                "id": tc.get("id", "call_%d" % i),
                "type": "function",
                "function": {"name": tc["name"],
                             "arguments": json.dumps(tc.get("arguments", {}))},
            }
            for i, tc in enumerate(spec["tool_calls"])
        ]
        finish = "tool_calls"
    else:
        message["content"] = (mistral_chunks(spec) if MODE == "mistral"
                              else spec.get("content", ""))
    return {
        "id": "chatcmpl-%d" % int(time.time()),
        "object": "chat.completion",
        "created": int(time.time()),
        "model": model,
        "choices": [{"index": 0, "message": message, "finish_reason": finish}],
    }


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def _body(self):
        length = int(self.headers.get("Content-Length", 0))
        return self.rfile.read(length) if length else b""

    def _send_json(self, code, obj, headers=None):
        data = json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        for key, value in (headers or {}).items():
            self.send_header(key, value)
        self.end_headers()
        self.wfile.write(data)

    def _send_sse(self, lines):
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Cache-Control", "no-cache")
        self.end_headers()
        for obj in lines:
            self.wfile.write(("data: %s\n\n" % json.dumps(obj)).encode())
            self.wfile.flush()
        self.wfile.write(b"data: [DONE]\n\n")
        self.wfile.flush()

    def do_GET(self):
        body = self._body()
        log_line(LOG, {"ts": time.time(), "method": "GET", "path": self.path,
                       "body": body.decode(errors="replace")})
        if self.path == "/v1/models":
            self._send_json(200, {"object": "list",
                                  "data": [{"id": "fake-model", "object": "model"}]})
            status = 200
        else:
            self._send_json(404, {"error": {"message": "not found",
                                            "type": "invalid_request_error"}})
            status = 404
        log_line(LOG, {"ts": time.time(), "method": "RESPONSE", "path": self.path,
                       "status": status})

    def do_POST(self):
        body = self._body()
        try:
            request = json.loads(body)
        except ValueError:
            request = None
        log_line(LOG, {"ts": time.time(), "method": "POST", "path": self.path,
                       "body": body.decode(errors="replace")})
        if self.path != "/v1/chat/completions":
            self._send_json(404, {"error": {"message": "not found",
                                            "type": "invalid_request_error"}})
            return
        model = (request or {}).get("model", "fake-model")
        if MODE == "429":
            self._send_json(429, RATE_LIMIT_BODY, {"Retry-After": "20"})
            return
        if MODE == "mistral":
            # Mistral rejects an assistant message that carries a field it does not accept
            # (design D10, reproduced against api.mistral.ai): 422 extra_forbidden.
            rejection = mistral_rejection(request)
            if rejection is not None:
                log_line(LOG, {"ts": time.time(), "method": "RESPONSE", "path": self.path,
                               "status": 422, "body": json.dumps(rejection)})
                self._send_json(422, rejection)
                return
        spec = next_response(request)
        if spec.get("mode") == "429":
            self._send_json(429, RATE_LIMIT_BODY, {"Retry-After": "20"})
            return
        if (request or {}).get("stream"):
            lines = sse_lines(spec, model)
            log_line(LOG, {"ts": time.time(), "method": "RESPONSE", "path": self.path,
                           "body": json.dumps(lines)})
            self._send_sse(lines)
        else:
            answer = completion(spec, model)
            log_line(LOG, {"ts": time.time(), "method": "RESPONSE", "path": self.path,
                           "body": json.dumps(answer)})
            self._send_json(200, answer)


def dns_server():
    """Answer A queries for the configured names, refuse unknown names, log every query.

    A known name asked for a record type it does not have (AAAA) gets NOERROR with no
    answers (NODATA), not REFUSED: REFUSED is a server failure, and Bun retries the whole
    lookup until the run's budget ends (EAI_AGAIN) while glibc tolerates it.
    """
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    sock.bind(("0.0.0.0", DNS_PORT))
    while True:
        data, addr = sock.recvfrom(512)
        try:
            qid = data[0:2]
            i = 12
            labels = []
            while data[i] != 0:
                length = data[i]
                labels.append(data[i + 1:i + 1 + length].decode())
                i += 1 + length
            i += 1
            qname = ".".join(labels).lower()
            qtype = int.from_bytes(data[i:i + 2], "big")
            question = data[12:i + 4]
            log_line(DNS_LOG, {"ts": time.time(), "qname": qname, "qtype": qtype,
                               "peer": addr[0]})
            if qname in ANSWERS and qtype == 1:  # A
                answer = (b"\xc0\x0c" + (1).to_bytes(2, "big") + (1).to_bytes(2, "big")
                          + (60).to_bytes(4, "big") + (4).to_bytes(2, "big")
                          + bytes(int(part) for part in ANSWERS[qname].split(".")))
                response = (qid + (0x8180).to_bytes(2, "big") + (1).to_bytes(2, "big")
                            + (1).to_bytes(2, "big") + b"\x00\x00\x00\x00"
                            + question + answer)
            elif qname in ANSWERS:
                # NODATA: the name exists but has no record of this type (no IPv6).
                response = (qid + (0x8180).to_bytes(2, "big") + (1).to_bytes(2, "big")
                            + b"\x00\x00" * 3 + question)
            else:
                # REFUSED: the run tried to resolve a host that is not the model server.
                response = (qid + (0x8185).to_bytes(2, "big") + b"\x00\x00\x00\x00\x00\x00\x00\x00"
                            + question)
            sock.sendto(response, addr)
        except Exception as exc:  # a malformed query must not kill the server
            log_line(DNS_LOG, {"ts": time.time(), "error": str(exc)})


def main():
    if DNS_PORT:
        threading.Thread(target=dns_server, daemon=True).start()
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(CERT, KEY)
    httpd = ThreadingHTTPServer(("0.0.0.0", PORT), Handler)
    httpd.socket = context.wrap_socket(httpd.socket, server_side=True)
    print("fake model server: https :%d dns udp :%d answers=%s mode=%s"
          % (PORT, DNS_PORT, ANSWERS, MODE or "script"), flush=True)
    httpd.serve_forever()


main()
