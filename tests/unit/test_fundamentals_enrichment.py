"""펀더멘털 enrichment (Piotroski/SUE soft 태그) 펀넬 배선 (T6)."""
from __future__ import annotations

from v3_discord.scanner.signal_enrichment import (
    TAG_FUND_QUALITY_STRONG,
    TAG_FUND_QUALITY_WEAK,
    TAG_SUE_DRIFT,
    TAG_SUE_PREMIUM,
    enrich_fundamentals,
    fundamentals_vote,
)


def _strong_by_label():
    # high Piotroski (improving everything) + strong SUE (big recent EPS jump on stable history).
    inc = {
        "202512": {"stac_yymm": "202512", "thtr_ntin": "100", "op_prfi": "130",
                   "sale_account": "5000"},
        "202412": {"stac_yymm": "202412", "thtr_ntin": "80", "op_prfi": "90", "sale_account": "4000"},
    }
    bal = {
        "202512": {"stac_yymm": "202512", "total_aset": "10000", "cpfn": "1000"},
        "202412": {"stac_yymm": "202412", "total_aset": "9000", "cpfn": "1000"},
    }
    pro = {
        "202512": {"stac_yymm": "202512", "cptl_ntin_rate": "8.0", "sale_totl_rate": "30.0"},
        "202412": {"stac_yymm": "202412", "cptl_ntin_rate": "6.0", "sale_totl_rate": "28.0"},
    }
    fin = {
        # varied history → non-zero std → REAL (non-fallback) SUE.
        "202512": {"stac_yymm": "202512", "lblt_rate": "40.0", "eps": "5000"},
        "202412": {"stac_yymm": "202412", "lblt_rate": "50.0", "eps": "2000"},
        "202312": {"stac_yymm": "202312", "lblt_rate": "55.0", "eps": "1900"},
        "202212": {"stac_yymm": "202212", "lblt_rate": "60.0", "eps": "1750"},
    }
    sta = {
        "202512": {"stac_yymm": "202512", "crnt_rate": "180.0", "lblt_rate": "40.0"},
        "202412": {"stac_yymm": "202412", "crnt_rate": "150.0", "lblt_rate": "50.0"},
    }
    return {"income-statement": inc, "balance-sheet": bal, "profit-ratio": pro,
            "financial-ratio": fin, "stability-ratio": sta}


def test_strong_fundamentals_tags():
    v = fundamentals_vote(_strong_by_label())
    assert v is not None
    assert v.engine_name == "fundamentals"
    assert TAG_FUND_QUALITY_STRONG in v.votes
    assert TAG_SUE_PREMIUM in v.votes
    assert v.family_scores == {}        # measure-then-weight
    assert v.allowed_playbooks == []    # tag-only


def test_none_or_empty_is_omit():
    assert fundamentals_vote(None) is None
    assert fundamentals_vote({}) is None


def test_fallback_sue_not_tagged():
    # Codex MEDIUM: zero-std EPS history → fallback SUE → must NOT get the SUE_PREMIUM tag
    # (only real std-based SUE earns it, keeping the measurement cohort clean).
    bl = _strong_by_label()
    bl["financial-ratio"]["202512"]["eps"] = "3000"
    bl["financial-ratio"]["202412"]["eps"] = "2000"
    bl["financial-ratio"]["202312"]["eps"] = "1000"
    bl["financial-ratio"]["202212"]["eps"] = "0"   # yoy=[1000,1000,1000]→historical[1000,1000] std=0
    v = fundamentals_vote(bl)
    # quality tag may still appear, but no SUE tag (fallback).
    assert v is None or (TAG_SUE_PREMIUM not in v.votes and TAG_SUE_DRIFT not in v.votes)


def test_low_coverage_no_quality_tag():
    # only net_income present on both periods → coverage 1 < min_coverage → no quality tag.
    bl = {
        "income-statement": {"202512": {"stac_yymm": "202512", "thtr_ntin": "10"},
                             "202412": {"stac_yymm": "202412", "thtr_ntin": "5"}},
        "balance-sheet": {"202512": {"stac_yymm": "202512"}, "202412": {"stac_yymm": "202412"}},
        "profit-ratio": {"202512": {"stac_yymm": "202512"}, "202412": {"stac_yymm": "202412"}},
        "financial-ratio": {"202512": {"stac_yymm": "202512"}, "202412": {"stac_yymm": "202412"}},
        "stability-ratio": {"202512": {"stac_yymm": "202512"}, "202412": {"stac_yymm": "202412"}},
    }
    v = fundamentals_vote(bl)
    # no quality tag (low coverage) and no SUE (no eps) → omit.
    assert v is None or TAG_FUND_QUALITY_STRONG not in v.votes


def test_sue_drift_tagged():
    bl = _strong_by_label()
    # make the latest EPS collapse → strong drift.
    bl["financial-ratio"]["202512"]["eps"] = "100"   # big drop vs 2000 history
    v = fundamentals_vote(bl)
    assert v is not None
    assert TAG_SUE_DRIFT in v.votes
    assert TAG_SUE_PREMIUM not in v.votes


class _FakeProvider:
    def __init__(self, bl):
        self._bl = bl

    def get_fundamentals(self, symbol):
        return self._bl


def test_enrich_fundamentals_with_provider():
    votes = enrich_fundamentals("005930", fundamentals_provider=_FakeProvider(_strong_by_label()))
    assert any(v.engine_name == "fundamentals" for v in votes)


def test_enrich_no_provider_empty():
    assert enrich_fundamentals("005930") == []


def test_weak_fundamentals_tag():
    bl = _strong_by_label()
    # invert all 9 criteria → F-score 0 → WEAK.
    bl["income-statement"]["202512"]["thtr_ntin"] = "-50"       # NI<0 (#1)
    bl["income-statement"]["202512"]["op_prfi"] = "-60"         # CFO<0 (#2) and CFO<NI (#4: -60<-50)
    bl["income-statement"]["202512"]["sale_account"] = "3000"    # turnover down (#9): 3000/8000<prior
    bl["profit-ratio"]["202512"]["cptl_ntin_rate"] = "2.0"      # ROA down (#3)
    bl["profit-ratio"]["202512"]["sale_totl_rate"] = "20.0"      # margin down (#8)
    bl["financial-ratio"]["202512"]["lblt_rate"] = "70.0"        # leverage up (#5)
    bl["stability-ratio"]["202512"]["lblt_rate"] = "70.0"
    bl["stability-ratio"]["202512"]["crnt_rate"] = "100.0"       # current ratio down (#6)
    bl["balance-sheet"]["202512"]["cpfn"] = "1100"             # new issuance (#7: 1100>1000)
    bl["balance-sheet"]["202512"]["total_aset"] = "8000"        # (#9 denom)
    v = fundamentals_vote(bl)
    assert v is not None
    assert TAG_FUND_QUALITY_WEAK in v.votes
