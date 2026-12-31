#!/usr/bin/env python3
"""Import SwiftUI's Localizable.xcstrings into l10n/swiftui.json.

Usage: python3 scripts/l10n/import_swift_catalog.py \
    ~/Developer/Aagedal-Photo-Agent/"Aagedal Photo Agent/Resources/Localizable.xcstrings"

The output maps each English key to {lang: translation}. Rust-only strings live in the
other l10n/*.json files, which use the same shape and override this one. Never edit
l10n/swiftui.json by hand: re-run this script when SwiftUI's catalog changes.
"""
import json
import sys
from pathlib import Path

LANGS = ["nb", "de", "fr", "es", "zh-Hans"]


def main() -> None:
    src = Path(sys.argv[1]).expanduser()
    out = Path(__file__).resolve().parents[2] / "l10n" / "swiftui.json"
    catalog = json.loads(src.read_text(encoding="utf-8"))
    result = {}
    for key, entry in sorted(catalog["strings"].items()):
        locs = entry.get("localizations", {})
        row = {}
        for lang in LANGS:
            unit = locs.get(lang, {}).get("stringUnit")
            if unit and unit.get("value"):
                row[lang] = unit["value"]
        if row:
            result[key] = row
    out.write_text(
        json.dumps(result, ensure_ascii=False, indent=0, sort_keys=True) + "\n",
        encoding="utf-8",
    )
    print(f"wrote {len(result)} keys to {out}")


if __name__ == "__main__":
    main()
