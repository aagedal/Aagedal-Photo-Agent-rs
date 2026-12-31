#!/bin/bash
# Builds an AAGEDAL_PHOTO_AGENT_DATA_DIR from a copy made by copy_real_swift_data.sh, for a
# smoke run of the Rust app against a real user's data without touching the originals.
#
# Usage:
#   scripts/real-data/seed_data_dir.sh <copy> <data dir> [--rust-state] [<folder id>...]
#
#   --rust-state   also seed <data dir>/rust-state from the copied Rust state, so the app's
#                  one-time migrations run as on the user's next real launch.
#
# Under the data-dir override iCloud is off, so a library SwiftUI keeps in iCloud
# (`<library>.iCloudEnabled`) is seeded from the iCloud copy into its local folder.
# Photo folders go to <data dir>/photos/<id>. Then run, for example:
#   AAGEDAL_PHOTO_AGENT_DATA_DIR=<data dir> target/debug/aagedal-photo-agent <data dir>/photos/f01
set -euo pipefail

usage() { sed -n '2,15p' "$0" | sed 's/^# \{0,1\}//'; exit 2; }
[[ $# -ge 2 ]] || usage
copy=$(cd "$1" && pwd -P); shift
dir=$1; shift
rust_state=0
ids=()
while [[ $# -gt 0 ]]; do
  case $1 in
    --rust-state) rust_state=1; shift ;;
    -h|--help) usage ;;
    *) ids+=("$1"); shift ;;
  esac
done

parent=$(cd "$(dirname "$dir")" 2>/dev/null && pwd -P) || { echo "missing parent of $dir" >&2; exit 1; }
dir="$parent/$(basename "$dir")"
case "$dir/" in
  "$HOME"/Library/*|"$HOME"/Pictures/*) echo "refusing: $dir is not a scratch folder" >&2; exit 1 ;;
esac
if [[ -e $dir && -n $(ls -A "$dir") ]]; then
  echo "refusing: $dir is not empty" >&2; exit 1
fi
mkdir -p "$dir"
chmod 700 "$dir"

[[ -d $copy/app-support ]] && rsync -a "$copy/app-support/" "$dir/"
for lib in Lists:keywordLists KnownPeople:knownPeople Teams:teams Templates:templates Watermarks:watermarks; do
  folder=${lib%%:*}; key="${lib##*:}.iCloudEnabled"
  enabled=$(python3 -I -c 'import json,sys; print(bool(json.load(open(sys.argv[1])).get(sys.argv[2])))' \
    "$copy/defaults.json" "$key" 2>/dev/null || echo False)
  if [[ $enabled == True && -d $copy/icloud/$folder ]]; then
    rm -rf "${dir:?}/$folder"
    rsync -a "$copy/icloud/$folder/" "$dir/$folder/"
  fi
done
[[ -d $copy/secondary ]] && rsync -a "$copy/secondary/" "$dir/AagedalPhotoAgent/"
[[ -f $copy/defaults.json ]] && cp -p "$copy/defaults.json" "$dir/defaults.json"
if [[ $rust_state == 1 && -d $copy/rust-state-real ]]; then
  rsync -a "$copy/rust-state-real/" "$dir/rust-state/"
fi
for id in "${ids[@]}"; do
  mkdir -p "$dir/photos"
  cp -R -c -p "$copy/folders/$id" "$dir/photos/$id" 2>/dev/null || cp -R -p "$copy/folders/$id" "$dir/photos/$id"
done
echo "seeded $dir"
