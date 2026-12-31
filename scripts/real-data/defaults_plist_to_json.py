#!/usr/bin/env python3
"""Convert an exported preferences plist into the JSON store `SwiftDefaults::json_file` reads.

Usage:
    defaults export aagedal.Aagedal-Photo-Agent /tmp/scratch/defaults.plist   # read-only
    python3 -I scripts/real-data/defaults_plist_to_json.py /tmp/scratch/defaults.plist /tmp/scratch/defaults.json

`defaults export` only reads the domain. Point AAGEDAL_PHOTO_AGENT_DATA_DIR at the folder that
holds the resulting `defaults.json` to run the Rust app or tests against a copy of the real
preferences, never the real domain.

Value mapping matches `swift_defaults::cf::from_plist`:
- bool, int, float, string, array and dict map to themselves (floats stay floats, so a
  `<real>2</real>` stays `2.0`);
- data becomes `{"$data": [bytes...]}`;
- dates become Unix seconds as a float.
"""

import datetime
import json
import plistlib
import sys


def convert(value):
    if isinstance(value, bool):
        return value
    if isinstance(value, int):
        return value
    if isinstance(value, float):
        return value
    if isinstance(value, str):
        return value
    if isinstance(value, (bytes, bytearray)):
        return {"$data": list(value)}
    if isinstance(value, datetime.datetime):
        if value.tzinfo is None:
            value = value.replace(tzinfo=datetime.timezone.utc)
        return float(value.timestamp())
    if isinstance(value, list):
        return [convert(item) for item in value]
    if isinstance(value, dict):
        return {str(key): convert(item) for key, item in value.items()}
    if isinstance(value, plistlib.UID):
        return int(value.data)
    raise TypeError(f"unsupported plist value of type {type(value).__name__}")


def main(argv):
    if len(argv) != 3:
        print(__doc__.strip().splitlines()[2], file=sys.stderr)
        return 2
    with open(argv[1], "rb") as handle:
        root = plistlib.load(handle)
    if not isinstance(root, dict):
        print("expected a dictionary at the plist root", file=sys.stderr)
        return 1
    converted = {key: convert(value) for key, value in root.items()}
    with open(argv[2], "w", encoding="utf-8") as handle:
        json.dump(converted, handle, indent=2, sort_keys=True, ensure_ascii=False)
        handle.write("\n")
    print(f"wrote {len(converted)} keys", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
