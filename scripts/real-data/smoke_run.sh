#!/bin/bash
# Launches the Rust app on a seeded data dir (seed_data_dir.sh) for a while without
# interaction, then lists every file it created, changed or removed there.
#
# Usage:
#   scripts/real-data/smoke_run.sh <data dir> <photo folder> [seconds] [app binary]
#
# The app runs with AAGEDAL_PHOTO_AGENT_DATA_DIR=<data dir>; the photo folder should be inside
# it (e.g. <data dir>/photos/f01). Only the process started here is stopped. stderr goes to
# <data dir>.stderr.log next to the data dir.
set -euo pipefail
[[ $# -ge 2 ]] || { sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'; exit 2; }
dir=$(cd "$1" && pwd -P)
folder=$2
seconds=${3:-20}
app=${4:-target/debug/aagedal-photo-agent}
case "$dir/" in
  "$HOME"/Library/*|"$HOME"/Pictures/*) echo "refusing: $dir is not a scratch folder" >&2; exit 1 ;;
esac

snapshot() { # <out file>
  python3 -I - "$dir" "$1" <<'PY'
import hashlib, os, sys, json
root, out = sys.argv[1], sys.argv[2]
state = {}
for base, dirs, files in os.walk(root):
    for name in files:
        path = os.path.join(base, name)
        try:
            st = os.lstat(path)
            with open(path, 'rb') as f:
                digest = hashlib.sha256(f.read()).hexdigest()
        except OSError:
            continue
        state[os.path.relpath(path, root)] = [digest, st.st_mtime_ns]
json.dump(state, open(out, 'w'))
PY
}

before=$(mktemp); after=$(mktemp)
trap 'rm -f "$before" "$after"' EXIT
snapshot "$before"
log="$dir.stderr.log"
AAGEDAL_PHOTO_AGENT_DATA_DIR="$dir" "$app" "$folder" 2>"$log" >/dev/null &
pid=$!
sleep "$seconds"
kill "$pid" 2>/dev/null || true
wait "$pid" 2>/dev/null || true
snapshot "$after"

python3 -I - "$before" "$after" <<'PY'
import json, sys
a, b = (json.load(open(p)) for p in sys.argv[1:3])
for path in sorted(set(a) | set(b)):
    if path not in a:
        print(f"created  {path}")
    elif path not in b:
        print(f"removed  {path}")
    elif a[path][0] != b[path][0]:
        print(f"changed  {path}")
    elif a[path][1] != b[path][1]:
        print(f"touched  {path} (same bytes, new mtime)")
PY
echo "stderr: $log ($(wc -l < "$log") lines)"
