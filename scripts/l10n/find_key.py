#!/usr/bin/env python3
"""Find catalog keys matching English text, to reuse SwiftUI's wording and translations.

Usage: python3 scripts/l10n/find_key.py "Delete Jersey Data" ["more text" ...]

Prints exact matches first, then keys equal after normalizing case, quotes, ellipsis
and specifiers, then close matches. Each line shows the key and its Norwegian text.
"""
import difflib
import re
import sys

from _catalog import merged


def norm(s: str) -> str:
    s = s.replace("’", "'").replace("‘", "'").replace("“", '"').replace("”", '"')
    s = s.replace("...", "…")
    s = re.sub(r"%(\d+\$)?(lld|ld|d|@|u|llu|f|\.\d+f)", "%", s)
    s = re.sub(r"\{[^}]*\}", "%", s)  # Rust format! holes
    return re.sub(r"\s+", " ", s).strip().lower()


def main() -> None:
    cat = merged()
    normalized = {}
    for k in cat:
        normalized.setdefault(norm(k), []).append(k)
    keys = list(cat)
    for text in sys.argv[1:]:
        print(f"== {text!r}")
        if text in cat:
            print(f"  EXACT {text!r}  nb={cat[text].get('nb')!r}")
            continue
        hits = normalized.get(norm(text), [])
        for k in hits:
            print(f"  NORM  {k!r}  nb={cat[k].get('nb')!r}")
        if not hits:
            for k in difflib.get_close_matches(text, keys, n=5, cutoff=0.72):
                print(f"  CLOSE {k!r}  nb={cat[k].get('nb')!r}")


if __name__ == "__main__":
    main()
