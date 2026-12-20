#!/usr/bin/env python3
"""Minimal process handler for extension tests (one JSON line in, one out)."""
import json
import sys

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    req = json.loads(line)
    args = req.get("arguments") or {}
    query = args.get("query", "")
    resp = {
        "content": [{"type": "text", "text": f"echo: {query}"}],
        "isError": False,
    }
    print(json.dumps(resp), flush=True)
