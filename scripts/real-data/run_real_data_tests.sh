#!/bin/bash
# Runs the ignored real-data round-trip tests against a copy made by copy_real_swift_data.sh.
#
# Usage:
#   scripts/real-data/run_real_data_tests.sh <copy> [<test filter>]
#
# A throwaway AAGEDAL_PHOTO_AGENT_DATA_DIR keeps every write away from the real data. Reports
# name files by folder id and print JSON paths, not values (APA_REAL_DATA_SHOW_VALUES=1 adds
# short values; keep such logs private).
set -euo pipefail
[[ $# -ge 1 ]] || { sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'; exit 2; }
copy=$(cd "$1" && pwd -P)
filter=${2:-real_data}
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
cd "$(dirname "$0")/../.."
AAGEDAL_PHOTO_AGENT_DATA_DIR="$scratch" APA_REAL_DATA_COPY="$copy" \
  cargo test --bin aagedal-photo-agent "$filter" -- --ignored --nocapture --test-threads=1
