#!/usr/bin/env python3
"""Merge translations into a Rust catalog, checking languages and format specifiers.

Usage: python3 scripts/l10n/add_translations.py l10n/rust-<area>.json input.json [...]

Each input is {english_key: {nb, de, fr, es, zh-Hans}}. Rows missing a language, or whose
specifiers differ from the key's, are rejected and listed; the rest are merged.
Follow docs/localization-translation-guide.md for tone and the glossary.
"""
import sys
from pathlib import Path

from _catalog import LANGS, load, save, signature


def main() -> None:
    target = Path(sys.argv[1])
    if target.name == "swiftui.json":
        sys.exit("l10n/swiftui.json is imported from SwiftUI; add Rust strings to another file")
    catalog = load(target)
    rejected = 0
    for inp in sys.argv[2:]:
        for key, row in load(Path(inp)).items():
            problems = [l for l in LANGS if not row.get(l)]
            problems += [
                f"{l} specifiers" for l in LANGS if row.get(l) and signature(row[l]) != signature(key)
            ]
            if problems:
                rejected += 1
                print(f"REJECTED {key!r}: {', '.join(problems)}")
                continue
            catalog[key] = {l: row[l] for l in LANGS}
    save(target, catalog)
    print(f"{target}: {len(catalog)} keys ({rejected} rejected)")
    sys.exit(1 if rejected else 0)


if __name__ == "__main__":
    main()
