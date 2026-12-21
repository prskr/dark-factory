#!/usr/bin/env python3
"""Stub factory MCP server over stdio for the Mistral Vibe live test (task 7.6).

Mounted into the harness container and connected through session/new mcpServers (server name
`factory`, run with the harness prefix's python). It speaks newline-delimited JSON-RPC:
initialize, tools/list (the tools `recall` and `write_artifact`) and tools/call. Vibe discovers
the tools through search_tool_functions and calls them through run_typescript; the ACP
projection surfaces the call as a tool_call with _meta.tool_name "mcp_factory.recall" (spike
task 1.3), which the "Tool list" case asserts.
"""

import json
import sys

TOOLS = [
    {
        "name": "recall",
        "description": "Recall a fact from the factory knowledge base.",
        "inputSchema": {
            "type": "object",
            "properties": {"query": {"type": "string"}},
            "required": ["query"],
        },
    },
    {
        "name": "write_artifact",
        "description": "Write an artifact to the factory artifact store.",
        "inputSchema": {
            "type": "object",
            "properties": {"name": {"type": "string"}, "content": {"type": "string"}},
            "required": ["name", "content"],
        },
    },
]


def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()


def main():
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            msg = json.loads(line)
        except ValueError:
            continue
        method = msg.get("method")
        mid = msg.get("id")
        if method == "initialize":
            send({"jsonrpc": "2.0", "id": mid, "result": {
                "protocolVersion": msg.get("params", {}).get("protocolVersion", "2025-06-18"),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "factory", "version": "1.0.0"}}})
        elif method == "notifications/initialized":
            pass
        elif method == "tools/list":
            send({"jsonrpc": "2.0", "id": mid, "result": {"tools": TOOLS}})
        elif method == "tools/call":
            params = msg.get("params", {})
            name = params.get("name")
            args = params.get("arguments", {})
            if name == "recall":
                text = "recalled: %s" % args.get("query")
            elif name == "write_artifact":
                text = "written: %s" % args.get("name")
            else:
                text = "unknown tool %s" % name
            send({"jsonrpc": "2.0", "id": mid, "result": {
                "content": [{"type": "text", "text": text}]}})
        elif method == "ping":
            send({"jsonrpc": "2.0", "id": mid, "result": {}})


main()
