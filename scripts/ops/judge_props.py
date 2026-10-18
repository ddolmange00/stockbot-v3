"""Offline mirror of stock-judge property.rs checks 5, 10 and 11 over strategies/judge/*.toml, so all
violations show at once (the boot validator reports only the first). Mirror only: the Rust validator decides.

usage: python -X utf8 judge_props.py <repo root>
"""
import re
import sys
import tomllib
from pathlib import Path

root = Path(sys.argv[1])
judge = root / "strategies" / "judge"
cat = tomllib.loads((judge / "catalogue.toml").read_text(encoding="utf-8"))
preds = {p["name"]: p for p in cat.get("predicate", [])}

TOK = re.compile(r"\s*(>=|<=|==|!=|>|<|\(|\)|[A-Za-z_][A-Za-z0-9_.]*|-?\d+(?:\.\d+)?|[+\-*/])")
CMP = {">", "<", ">=", "<=", "==", "!="}


def tokens(text):
    out, i = [], 0
    while i < len(text):
        m = TOK.match(text, i)
        if not m:
            if text[i:].strip() == "":
                break
            raise ValueError(f"bad token at {text[i:i+20]!r}")
        out.append(m.group(1))
        i = m.end()
    return out


def truths(text):
    """[(atom, under_odd_not)] for bare truth atoms; compared names are not truths."""
    t = tokens(text)
    res = []
    pos = 0

    def peek():
        return t[pos] if pos < len(t) else None

    def eat():
        nonlocal pos
        pos += 1
        return t[pos - 1]

    def p_or(neg):
        p_and(neg)
        while peek() == "OR":
            eat()
            p_and(neg)

    def p_and(neg):
        p_not(neg)
        while peek() == "AND":
            eat()
            p_not(neg)

    def p_not(neg):
        if peek() == "NOT":
            eat()
            p_not(not neg)
        else:
            p_prim(neg)

    def p_value():
        # one arithmetic term chain, names here are values
        eat()
        while peek() in {"+", "-", "*", "/"}:
            eat()
            eat()

    def p_prim(neg):
        if peek() == "(":
            eat()
            p_or(neg)
            assert eat() == ")"
            return
        start = pos
        p_value()
        if peek() in CMP:
            eat()
            p_value()
            return
        if pos - start == 1 and re.match(r"[A-Za-z_]", t[start]) and t[start] not in {"TRUE", "FALSE"}:
            res.append((t[start], neg))

    p_or(False)
    assert pos == len(t), (text, t[pos:])
    return res


found = []
for f in sorted(judge.glob("*.toml")):
    if f.name == "catalogue.toml":
        continue
    table = tomllib.loads(f.read_text(encoding="utf-8"))
    rows = table.get("row", [])
    # table.rs Row::is_default / NoDefaultRow: the last row has no state, no event, TRUE, no change.
    last = rows[-1] if rows else {}
    if rows and not (
        not last.get("state") and not last.get("event") and str(last.get("when", "")).strip().upper() == "TRUE"
        and "next" not in last and not last.get("do") and "code" not in last
        and not last.get("independent") and not last.get("protective") and not last.get("refusal_codes")
    ):
        found.append((f.name, last.get("id", "?"), "default", "last row", "not a bare default row (NoDefaultRow)"))
    for row in rows:
        when = row.get("when")
        if not when:
            continue
        acts = bool(row.get("do")) or ("next" in row)
        negs = {}
        for atom, neg in truths(when):
            negs[atom] = negs.get(atom, False) or neg
        refusal = row.get("refusal_codes", {}) or {}
        for atom in negs:
            p = preds.get(atom)
            if row.get("protective") and p and p.get("unknown") != "hold" and not p.get("protective_skip_basis"):
                found.append((f.name, row["id"], 5, atom, p.get("unknown")))
        for atom, neg in negs.items():
            if not neg:
                continue
            if atom in refusal:
                found.append((f.name, row["id"], 11, atom, "refusal code under NOT"))
            if not acts:
                continue
            p = preds.get(atom)
            if p and p.get("unknown") != "hold" and not p.get("under_not"):
                found.append((f.name, row["id"], 10, atom, p.get("unknown")))

for x in found:
    print(*x)
print(f"{len(found)} findings")
