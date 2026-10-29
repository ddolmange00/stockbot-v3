"""G2 전략 감사 M6 — 종목 등급 S 의 분포와 [U] 문턱 분위표 제안 (`plan/impl/FLOW-1018.md` §1-7 '10. G2 감사 보정' M5·M6).

    C:\\stock\\venv-dev\\Scripts\\python.exe scripts\\research\\stock_grade_quantiles.py report [--lake L] [--market KR|US] [--out O]
    C:\\stock\\venv-dev\\Scripts\\python.exe scripts\\research\\stock_grade_quantiles.py selfcheck

무엇을 재나:
* 표본 = features lake 의 `scrin_story` 실행 전부(시장별 `features/market=<M>/scope=INSTRUMENT/set=scrin_story`, 기간마다 CURRENT 세대) —
  (종목, 실행 시각) 한 행 = 한 번의 등급 판정. 같은 시각의 같은 열이 여럿이면 가장 늦게 쓰인 행(available_at_ns 최대).
* S = 등급 전용 표(`stock-strategy` `playbook::story::StoryContext::Grade`, stock-grade.2026-10-29.2)로 자른 스토리 점수 — 실적 성장
  2/9 · 서프라이즈 · 중요 공시 · 테마 주도 · 뉴스 어조 1/6 씩 · 큰손 순매수 1/9(상승일 ÷ 하락일 거래량은 10-29 부터 등급 항목 아님 —
  10-18 의 .20 · .15 · .15 · .15 · .10 · .15 비율 그대로). 항목 정규화는 `playbook::story::readings` 와 같다
  (아래 `ITEMS` — Rust 를 바꾸면 여기도 바꾸고 `selfcheck` 가 `golden_story` 의 등급 시험 값을 다시 맞춘다). 아는 항목 가중 합이
  0.5 미만이면 등급 없음(`STORY_COVERAGE_LOW`), 아는 항목 0 이면 `STORY_NO_KNOWN_ITEM` — 둘 다 분위에서 빠지고 수만 센다.
* 보고: 시장별 실행 수 · 등급 없음 비율(원인별) · 등급이 선 S 의 분위(p5 … p95) · 지금 문턱(S ≥ .75 · A ≥ .55 · B ≥ .35)이 만드는
  등급별 비율 · 제안 문턱.

제안 규칙(사전 고정 — 결과를 보고 바꾸지 않는다): S = p90 · A = p70 · B = p40(위 10 % · 다음 20 % · 다음 30 % · 아래 40 %), 0.01
단위 내림. 제안일 뿐이다 — 문턱(`STOCK_GRADE_CUTS_PPM`)을 바꾸는 것은 리드 결정이고, 바꾸면 PM_RULE 판이 오른다. 이 분포는
표본 안(in-sample)이다: 같은 실행으로 문턱을 정하면 그 문턱의 효과는 이 표본으로 증명되지 않는다(표본 밖 = 고정 뒤 Shadow 전방).

입력이 없으면 쓰지 않고 끝낸다(종료 2) — 어떤 세트가 없는지 이름을 댄다. `data/` 원본은 읽기만 하고, 산출은 `--out` 아래에만 쓴다.
"""
from __future__ import annotations

import argparse
import json
import math
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
LAKE = REPO / "data" / "lake" / "features"
OUT = REPO / "data" / "research" / "stock-grade"
SET = "scrin_story"
PREFIX = f"{SET}__"
# stock_strategy::playbook::story::NEWS_TONE_RULE_CODE (= stock_analysis::news_tone::RULE_CODE).
NEWS_TONE_RULE_CODE = 2_026_101_801
# stock_strategy::playbook::profile::STOCK_GRADE_CUTS_PPM — S, A, B (C under the last).
CUTS = (0.75, 0.55, 0.35)
# The story's in-force coverage (story::STORY_IN_FORCE_PPM).
IN_FORCE = 0.5
QUANTILES = (5, 10, 20, 30, 40, 50, 60, 70, 80, 90, 95)
# 사전 고정 제안: S = p90 · A = p70 · B = p40.
PROPOSAL = (90, 70, 40)


def linear(raw: float, zero_at: float, one_at: float) -> float | None:
    """`score::Norm::Linear` — 0 at `zero_at`, 1 at `one_at`, clamped (either direction)."""
    if raw is None or not math.isfinite(raw) or one_at == zero_at:
        return None
    return min(1.0, max(0.0, (raw - zero_at) / (one_at - zero_at)))


def item_earn_growth(col, market):
    if col("eg_turnaround") == 1.0:
        return 1.0
    oi = col("eg_oi_yoy_pct")
    if oi is None:
        return None
    f = linear(oi, 0.0, 50.0)
    rev = col("eg_rev_yoy_pct")
    if f is not None and rev is not None and rev < 0.0:
        f = min(f, 0.5)
    return f


def item_surprise(col, market):
    return linear(col("es_surprise_pct"), 0.0, 20.0)


def item_catalyst(col, market):
    count = col("cf_count")
    if count is None:
        return None
    if count == 0.0:
        return 0.0
    severity, age = col("cf_severity"), col("cf_age")
    if severity is None or age is None:
        return None
    return linear(severity * max(5.0 - age, 0.0) / 5.0, 0.0, 30.0)


def item_theme(col, market):
    if col("tl_themes") == 0.0:
        return 0.0
    return linear(col("tl_top_pct"), 0.5, 0.1)


def item_net(col, market):
    return linear(col("sm_net20_adv_pct" if market == "KR" else "sm_13f_change_pct"), 0.0, 20.0)


def item_news(col, market):
    """G2 M9: 3일 호재 − 악재, −2 → +2 (story::news_tone_net); 다른 어조 규칙 판은 모름."""
    if col("ns_tone_rule") != float(NEWS_TONE_RULE_CODE):
        return None
    good, bad = col("ns_good_3d"), col("ns_bad_3d")
    if good is None or bad is None:
        return None
    return linear(good - bad, -2.0, 2.0)


# story::GRADE (stock-grade.2026-10-29.2) — (item, weight, f); the Rust ppm weights.
ITEMS = (
    ("earn_growth", 0.222222, item_earn_growth),
    ("earn_surprise", 0.166667, item_surprise),
    ("catalyst_filing", 0.166667, item_catalyst),
    ("theme_lead", 0.166667, item_theme),
    ("smart_money_net_buy", 0.111111, item_net),
    ("news_tone", 0.166666, item_news),
)


def grade_score(col, market):
    """(S or None, coverage, cause) — `story::grade_story` 위 `profile::grade_of`."""
    known_w, weighted = 0.0, 0.0
    for _, w, f_of in ITEMS:
        f = f_of(col, market)
        if f is not None:
            known_w += w
            weighted += w * f
    if known_w == 0.0:
        return None, 0.0, "STORY_NO_KNOWN_ITEM"
    s = weighted / known_w
    if known_w + 1e-12 < IN_FORCE:
        return None, known_w, "STORY_COVERAGE_LOW"
    return s, known_w, None


def selfcheck() -> int:
    """`golden_story` `the_grade_card_is_the_same_for_every_context` 의 값 — Rust 와 같은 정규화인지."""
    cols = {"eg_oi_yoy_pct": 50.0, "cf_count": 1.0, "cf_severity": 30.0, "cf_age": 0.0, "tl_themes": 1.0,
            "tl_top_pct": 0.1, "ns_tone_rule": float(NEWS_TONE_RULE_CODE), "ns_good_3d": 2.0, "ns_bad_3d": 0.0}
    s, cov, cause = grade_score(cols.get, "KR")
    assert cause is None and abs(s - 1.0) < 1e-12 and abs(cov - 0.722222) < 1e-12, (s, cov, cause)
    assert linear(0.0, -2.0, 2.0) == 0.5, "no headline = 0.5"
    print("selfcheck ok: S 1.0 coverage 0.722222 (golden_story)")
    return 0


def current_gen(period: Path) -> Path | None:
    cur = period / "CURRENT"
    if not cur.exists():
        return None
    name = cur.read_text(encoding="utf-8").strip()
    gen = period / (name if name.startswith("gen-") else f"gen-{name}")
    return gen if gen.is_dir() else None


def load_runs(lake: Path, market: str):
    """(instrument, ts_ns) → {field: value or None} — MISSING 품질은 None(모름)."""
    import pyarrow.parquet as pq

    root = lake / "features" / f"market={market}" / "scope=INSTRUMENT" / f"set={SET}"
    if not root.is_dir():
        return None, f"{SET} 세트 없음: {root}"
    runs: dict = {}
    stamp: dict = {}
    files = 0
    for period in sorted(root.glob("period=*")):
        gen = current_gen(period)
        if gen is None:
            continue
        for part in sorted(gen.glob("*.parquet")):
            files += 1
            table = pq.read_table(part, columns=["instrument_id", "ts_ns", "feature_id", "value", "value_raw",
                                                 "value_scale", "available_at_ns", "quality"])
            for row in table.to_pylist():
                fid = row["feature_id"]
                if not fid.startswith(PREFIX):
                    continue
                key = (row["instrument_id"], row["ts_ns"])
                field = fid[len(PREFIX):]
                at = row["available_at_ns"]
                if stamp.get((key, field), -1) > at:
                    continue
                stamp[(key, field)] = at
                if row["quality"] == "MISSING":
                    value = None
                elif row["value"] is not None:
                    value = float(row["value"])
                elif row["value_raw"] is not None:
                    value = row["value_raw"] / 10 ** (row["value_scale"] or 0)
                else:
                    value = None
                runs.setdefault(key, {})[field] = value
    if not runs:
        return None, f"{SET} 세트에 실행 행 없음: {root} (읽은 파일 {files})"
    return runs, None


def quantile(sorted_values, q):
    if not sorted_values:
        return None
    idx = (len(sorted_values) - 1) * q / 100.0
    lo, hi = math.floor(idx), math.ceil(idx)
    return sorted_values[lo] + (sorted_values[hi] - sorted_values[lo]) * (idx - lo)


def report(lake: Path, markets, out: Path) -> int:
    result: dict = {"set": SET, "lake": str(lake), "story_rule": "story.2026-10-18.3", "cuts_now": CUTS,
                    "proposal_rule": "S=p90 A=p70 B=p40 (floor 0.01)", "sample": "IN_SAMPLE"}
    missing = []
    for market in markets:
        runs, why = load_runs(lake, market)
        if runs is None:
            missing.append(why)
            continue
        scores, causes = [], {}
        for (_, _), cols in runs.items():
            s, _, cause = grade_score(cols.get, market)
            if s is None:
                causes[cause] = causes.get(cause, 0) + 1
            else:
                scores.append(s)
        scores.sort()
        n = len(runs)
        per = {
            "runs": n,
            "graded": len(scores),
            "ungraded": causes,
            "quantiles": {f"p{q}": quantile(scores, q) for q in QUANTILES},
        }
        if scores:
            per["share_now"] = {
                "S": sum(s >= CUTS[0] for s in scores) / len(scores),
                "A": sum(CUTS[1] <= s < CUTS[0] for s in scores) / len(scores),
                "B": sum(CUTS[2] <= s < CUTS[1] for s in scores) / len(scores),
                "C": sum(s < CUTS[2] for s in scores) / len(scores),
            }
            per["proposal"] = {g: math.floor(quantile(scores, q) * 100) / 100 for g, q in zip("SAB", PROPOSAL)}
        result[market] = per
    if missing and len(missing) == len(markets):
        print("측정 미실행 — 입력 없음:\n  " + "\n  ".join(missing), file=sys.stderr)
        print("  만드는 길: stock-analysis screen-inputs 의 scrin_story 생산(T4.1) 실행 이력이 쌓인 뒤 다시.", file=sys.stderr)
        return 2
    result["missing"] = missing
    out.mkdir(parents=True, exist_ok=True)
    target = out / "stock_grade_quantiles.json"
    target.write_text(json.dumps(result, indent=1, ensure_ascii=False), encoding="utf-8")
    for market in markets:
        per = result.get(market)
        if not per:
            continue
        print(f"## {market}: runs {per['runs']} · graded {per['graded']} · ungraded {per['ungraded']}")
        print("| " + " | ".join(per["quantiles"]) + " |")
        print("|" + "---|" * len(per["quantiles"]))
        print("| " + " | ".join("-" if v is None else f"{v:.3f}" for v in per["quantiles"].values()) + " |")
        if "share_now" in per:
            print(f"now: {per['share_now']} · proposal: {per['proposal']}")
    print(f"report → {target} (IN_SAMPLE)")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    rp = sub.add_parser("report")
    rp.add_argument("--lake", type=Path, default=LAKE)
    rp.add_argument("--market", choices=("KR", "US"), action="append")
    rp.add_argument("--out", type=Path, default=OUT)
    sub.add_parser("selfcheck")
    args = ap.parse_args()
    if args.cmd == "selfcheck":
        return selfcheck()
    return report(args.lake, args.market or ["KR", "US"], args.out)


if __name__ == "__main__":
    sys.exit(main())
