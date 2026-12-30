"""Select gateways affected by this source change."""

import json
import subprocess
import sys
from pathlib import Path

gateways = {"asl", "echolink", "phone", "webrtc"}
base, head = sys.argv[1:]
changes = subprocess.check_output(["git", "diff", "--no-renames", "--name-only", "-z", base, head])
selected = set()
for name in changes.decode().split("\0"):
    if not name:
        continue
    parts = Path(name).parts
    if parts[0] != "gateways" or name.startswith("gateways/asl/rust/"):
        selected.update(gateways)
    elif len(parts) > 2 and parts[1] in gateways:
        selected.add(parts[1])
    else:
        raise SystemExit(f"Unknown gateway path: {name}")
print(json.dumps(sorted(selected)))
