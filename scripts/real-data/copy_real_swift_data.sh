#!/bin/bash
# Makes a private, read-only-sourced COPY of a Photo Agent (SwiftUI) user's data for the
# real-data round-trip tests (src/real_data_tests.rs) and the smoke run (seed_data_dir.sh).
#
# Usage:
#   scripts/real-data/copy_real_swift_data.sh <dest> [--import-root <dir>] [<photo folder>...]
#
# Sources are only read (rsync/cp from them, `defaults export`). <dest> must be a new or empty
# folder outside the real data locations; it holds private data, so delete it when done.
# Photo folders are copied shallowly: their top-level files (APFS clones when possible) and
# their hidden sidecar folders (.face_data, .photo_metadata, .photo_versions, ...).
set -euo pipefail

usage() { sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'; exit 2; }
[[ $# -ge 1 ]] || usage
dest=$1; shift
import_root=""
folders=()
while [[ $# -gt 0 ]]; do
  case $1 in
    --import-root) import_root=$2; shift 2 ;;
    -h|--help) usage ;;
    *) folders+=("$1"); shift ;;
  esac
done

support="$HOME/Library/Application Support"
swift_support="$support/Aagedal Photo Agent"
swift_secondary="$support/AagedalPhotoAgent"
rust_state="$support/aagedal-photo-agent"
icloud="$HOME/Library/Mobile Documents/iCloud~aagedal~Aagedal-Photo-Agent/Documents"
domain="aagedal.Aagedal-Photo-Agent"
here=$(cd "$(dirname "$0")" && pwd)

# Resolve <dest> without creating anything, then refuse the real data locations.
parent=$(cd "$(dirname "$dest")" 2>/dev/null && pwd -P) || { echo "missing parent of $dest" >&2; exit 1; }
dest="$parent/$(basename "$dest")"
for real in "$swift_support" "$swift_secondary" "$rust_state" "$HOME/Library/Mobile Documents" "$HOME/Pictures"; do
  real_resolved=$(cd "$real" 2>/dev/null && pwd -P || echo "$real")
  case "$dest/" in
    "$real_resolved"/*) echo "refusing: $dest is inside $real" >&2; exit 1 ;;
  esac
done
if [[ -e $dest && -n $(ls -A "$dest") ]]; then
  echo "refusing: $dest is not empty" >&2; exit 1
fi
mkdir -p "$dest"
chmod 700 "$dest"

# Large, regenerable folders (models and caches) are skipped.
copy_dir() { # <src> <dst> [rsync args...]
  local src=$1 dst=$2; shift 2
  if [[ -d $src ]]; then
    mkdir -p "$dst"
    rsync -a "$@" "$src/" "$dst/"
  fi
}
copy_dir "$swift_support" "$dest/app-support" \
  --exclude AIMaskModels --exclude Cache --exclude Components \
  --exclude DescriptionModels --exclude WhisperModels
copy_dir "$swift_secondary" "$dest/secondary"
copy_dir "$icloud" "$dest/icloud" --exclude '.*.icloud'
if [[ -d $rust_state ]]; then
  mkdir -p "$dest/rust-state-real"
  find "$rust_state" -maxdepth 1 -type f -name '*.json' -exec cp {} "$dest/rust-state-real/" \;
fi

# Preferences: `defaults export` only reads the domain.
if defaults export "$domain" "$dest/defaults.plist" 2>/dev/null; then
  python3 -I "$here/defaults_plist_to_json.py" "$dest/defaults.plist" "$dest/defaults.json"
else
  echo "note: no preferences domain $domain" >&2
fi

# Photo folders.
if [[ ${#folders[@]} -gt 0 ]]; then
  mkdir -p "$dest/folders"
  : > "$dest/folders/INDEX.tsv"
  n=0
  for folder in "${folders[@]}"; do
    n=$((n + 1))
    id=$(printf 'f%02d' "$n")
    out="$dest/folders/$id"
    mkdir -p "$out"
    printf '%s\t%s\n' "$id" "$folder" >> "$dest/folders/INDEX.tsv"
    # APFS clones (`cp -c`) keep large photos cheap; fall back to a plain copy elsewhere.
    find "$folder" -mindepth 1 -maxdepth 1 \( -type f -o \( -type d -name '.*' \) \) -print0 |
      while IFS= read -r -d '' item; do
        cp -R -c -p "$item" "$out/" 2>/dev/null || cp -R -p "$item" "$out/"
      done
  done
fi

if [[ -n $import_root ]]; then
  mkdir -p "$dest/import-root"
  cp -p "$import_root/.aagedal_import_ledger.jsonl" "$dest/import-root/"
fi

chmod -R go-rwx "$dest"
echo "copied to $dest"
