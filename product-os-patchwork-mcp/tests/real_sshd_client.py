"""Exercise MCP tools against the temporary server from real_sshd_dual.sh."""
import json
import os
import signal
import subprocess
import sys
from pathlib import Path


def main():
    mcp, patchwork, repository = sys.argv[1:]
    root = Path(repository)
    def timed_out(_signal, _frame):
        raise TimeoutError("MCP SSH integration test timed out")

    signal.signal(signal.SIGALRM, timed_out)
    signal.alarm(180)
    environment = os.environ.copy()
    for name in ("PATCHWORK_WORKING_DIRECTORY", "PATCHWORK_BIN", "PATCHWORK_CAPABILITY_TOKEN"):
        environment.pop(name, None)
    child = subprocess.Popen(
        [mcp, "--workloom", repository, "--patchwork-bin", patchwork,
         "--enable-coordinator", "--allow-coordinator-local-writes",
         "--allow-coordinator-remote-writes"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=environment,
    )
    try:
        def send(message):
            child.stdin.write(json.dumps(message) + "\n")
            child.stdin.flush()

        def request(identifier, method, params):
            send({"jsonrpc": "2.0", "id": identifier, "method": method, "params": params})
            while True:
                line = child.stdout.readline()
                if not line:
                    raise RuntimeError("MCP server closed its output")
                response = json.loads(line)
                if response.get("id") == identifier:
                    if "error" in response:
                        raise RuntimeError(response["error"])
                    return response["result"]

        request(1, "initialize", {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "ssh-integration-test", "version": "1"},
        })
        send({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}})

        def tool(identifier, name, arguments):
            result = request(identifier, "tools/call", {"name": name, "arguments": arguments})
            value = result["structuredContent"]
            if not value.get("ok"):
                raise RuntimeError(f"{name}: {value}")
            return value

        tool(2, "vcs.status", {})
        (root / "file").write_text("MCP publication over SSH\n")
        tool(3, "vcs.stage", {"paths": ["file"], "idempotency_key": "ssh-stage"})
        tool(4, "vcs.commit", {"message": "MCP SSH publication", "idempotency_key": "ssh-commit"})
        tool(5, "vcs.push", {"idempotency_key": "ssh-push"})
        replay = tool(6, "vcs.push", {"idempotency_key": "ssh-push"})
        assert replay["replayed"] is True
        tool(7, "vcs.fetch", {"idempotency_key": "ssh-fetch"})
        tool(8, "vcs.pull", {"idempotency_key": "ssh-pull"})
        preview = tool(9, "vcs.reconcile_preview", {})
        assert preview["data"]["observation"]["relation"] == "synchronized"
        child.stdin.close()
        assert child.wait(timeout=10) == 0
        print("MCP SSH stage, commit, push, fetch, pull and replay passed.")
    finally:
        if child.poll() is None:
            child.kill()
            child.wait()
        signal.alarm(0)


if __name__ == "__main__":
    main()
