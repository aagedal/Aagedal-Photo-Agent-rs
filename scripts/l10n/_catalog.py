"""Shared helpers for the l10n scripts (not run directly)."""
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
L10N = ROOT / "l10n"
SRC = ROOT / "src"
LANGS = ["nb", "de", "fr", "es", "zh-Hans"]

SPEC = re.compile(r"%(?:(\d+)\$)?[-+#0]*\d*(?:\.\d*)?(?:hh|h|ll|l|q|L|z|t|j)*([@dDiuUxXoOfFeEgGcCsSaAp%])")


def signature(fmt: str):
    sig, n = [], 0
    for m in SPEC.finditer(fmt):
        pos, conv = m.group(1), m.group(2)
        if conv == "%":
            continue
        if pos is None:
            n += 1
            pos = n
        kind = "string" if conv in "@sS" else "float" if conv in "fFeEgGaA" else "int"
        sig.append(f"{pos}:{kind}")
    return sorted(sig)


def load(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8")) if path.exists() else {}


def save(path: Path, data: dict) -> None:
    path.write_text(
        json.dumps(data, ensure_ascii=False, indent=1, sort_keys=True) + "\n", encoding="utf-8"
    )


def merged() -> dict:
    """All catalogs, SwiftUI's first, Rust's overriding (as build.rs merges them)."""
    files = sorted(L10N.glob("*.json"), key=lambda p: (p.name != "swiftui.json", p.name))
    out = {}
    for f in files:
        for k, row in load(f).items():
            out.setdefault(k, {}).update({l: v for l, v in row.items() if v})
    return out


TR = re.compile(r'\btr!\(\s*"((?:[^"\\]|\\.)*)"', re.S)


def unescape(raw: str) -> str:
    raw = re.sub(r"\\\n\s*", "", raw)
    out, i = [], 0
    while i < len(raw):
        c = raw[i]
        if c == "\\" and i + 1 < len(raw):
            n = raw[i + 1]
            if n == "u":
                j = raw.index("}", i)
                out.append(chr(int(raw[i + 3 : j], 16)))
                i = j + 1
                continue
            out.append({"n": "\n", "t": "\t", "r": "\r", "0": "\0", "\\": "\\", '"': '"', "'": "'"}.get(n, "\\" + n))
            i += 2
            continue
        out.append(c)
        i += 1
    return "".join(out)


def source_keys(paths=None):
    """(key, file) for every tr!("…") literal under src/ (or the given files)."""
    files = [Path(p) for p in paths] if paths else sorted(SRC.rglob("*.rs"))
    for f in files:
        text = "\n".join(
            l for l in f.read_text(encoding="utf-8").splitlines() if not l.lstrip().startswith("//")
        )
        for m in TR.finditer(text):
            yield unescape(m.group(1)), f


def untranslatable(key: str) -> bool:
    stripped = re.sub(r"%lld|%@|%d|%%", "", key)
    return not any(ch.isalpha() for ch in stripped)
