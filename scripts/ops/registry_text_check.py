"""Offline mirror of stock-reasons build.rs check_ko / check_text over rust/stock-reasons/registry/*.toml:
screen text (ko, detail) holds no code-looking word (SCREAMING_SNAKE with an underscore), no blanket-unknown
word, and every {placeholder} is an argument. The build script decides; this finds every violation at once.

usage: python -X utf8 scripts/ops/registry_text_check.py [repo root]
"""
import re
import sys
import tomllib
from pathlib import Path

root = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(".")
registry = root / "rust" / "stock-reasons" / "registry"
VAGUE = ["모름", "알 수 없음", "미상", "사유 미제공", "번역 없음"]
TOKEN = re.compile(r"[A-Za-z0-9_]+")


def codey(token: str) -> bool:
    return "_" in token and any(c.isupper() for c in token) and all(c.isupper() or c.isdigit() or c == "_" for c in token)


def check(text: str, args: set[str]) -> list[str]:
    out = []
    for word in VAGUE:
        if word in text:
            out.append(f"vague word {word!r}")
    for token in TOKEN.findall(text):
        if codey(token):
            out.append(f"code-looking word {token}")
    for name in re.findall(r"\{([^}]*)\}", text):
        if name not in args:
            out.append(f"placeholder {{{name}}} not an argument")
    return out


found = []
for f in sorted(registry.glob("*.toml")):
    data = tomllib.loads(f.read_text(encoding="utf-8"))
    rows = data.get("reason", [])
    for r in rows:
        args = set((r.get("args") or {}).keys())
        for field in ("ko", "detail"):
            text = r.get(field)
            if text:
                for problem in check(text, args):
                    found.append((f.name, r.get("code", "?"), field, problem))
for x in found:
    print(*x)
print(f"{len(found)} findings")
