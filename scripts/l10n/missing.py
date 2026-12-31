#!/usr/bin/env python3
"""List tr!("…") keys under src/ that lack a translation in any language.

Usage:
  python3 scripts/l10n/missing.py              # every file
  python3 scripts/l10n/missing.py src/app/x.rs # only these files
  python3 scripts/l10n/missing.py --template out.json [files…]
      writes {key: {nb:"", de:"", fr:"", es:"", zh-Hans:""}} to fill in and pass to
      add_translations.py
"""
import json
import sys

from _catalog import LANGS, merged, source_keys, untranslatable


def main() -> None:
    args = sys.argv[1:]
    template = None
    if args[:1] == ["--template"]:
        template, args = args[1], args[2:]
    cat = merged()
    missing = {}
    for key, f in source_keys(args or None):
        if untranslatable(key):
            continue
        langs = [l for l in LANGS if not cat.get(key, {}).get(l)]
        if langs:
            missing.setdefault(key, set()).add(str(f))
    for key in sorted(missing):
        print(f"{key!r}  ({', '.join(sorted(missing[key]))})")
    print(f"{len(missing)} missing", file=sys.stderr)
    if template:
        with open(template, "w", encoding="utf-8") as fh:
            json.dump({k: {l: "" for l in LANGS} for k in sorted(missing)}, fh, ensure_ascii=False, indent=1)


if __name__ == "__main__":
    main()
