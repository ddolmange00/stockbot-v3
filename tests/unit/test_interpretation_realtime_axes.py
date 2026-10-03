"""해석 브리핑 사실 시트의 실시간 지수 축 + 실 스냅샷 tripwire(conftest) 자기 검증.

구 ``surface_export`` 테스트 파일에서 그 producer 삭제(STR-25) 뒤 남은, 살아 있는 모듈의 테스트다.
"""
from __future__ import annotations

import os


def test_real_surface_snapshot_tripwire_compares_content_not_mtime(tmp_path, monkeypatch):
    """conftest tripwire 자체 검증(S13 동반③): 판정 의미는 **내용 비교** 그대로다.

    구 구현은 테스트마다 실 스냅샷(실측 176MB)을 두 번 읽어 두 바이트열을 동시에 들고 비교했다
    (전수 17,000+ 테스트 × 2회). 지금은 (크기, mtime_ns, 파일 ID) 신원 + 스트리밍 sha256 이고 세대별 캐시가
    재계산을 막는다 — 같은 내용을 다시 쓴 경우는 여전히 **통과**해야 하고(무해), 내용이 바뀌면
    반드시 **다르게** 보여야 한다. 가드가 조용히 무력화되면 실 스냅샷 오염이 다시 초록으로 지나간다.
    """
    from tests import conftest as guard

    probe = tmp_path / "surface_snapshot.json"
    probe.write_bytes(b'{"a": 1}')
    first_identity, first_digest = guard._real_snapshot_fingerprint(probe)
    assert first_identity is not None and first_digest

    hashed = {"count": 0}
    original_digest = guard._real_snapshot_digest

    def _counted(path):
        hashed["count"] += 1
        return original_digest(path)

    monkeypatch.setattr(guard, "_real_snapshot_digest", _counted)
    assert guard._real_snapshot_fingerprint(probe)[1] == first_digest
    assert hashed["count"] == 0  # 같은 세대 = 재해시 0(캐시)

    # 같은 내용을 다시 써서 mtime 만 바꾼다 → 신원은 달라도 digest 는 같아야 한다(통과 의미 보존).
    os.utime(probe, (1_600_000_000, 1_600_000_000))
    rewritten_identity, rewritten_digest = guard._real_snapshot_fingerprint(probe)
    assert rewritten_identity != first_identity
    assert rewritten_digest == first_digest
    assert hashed["count"] == 1

    # 내용이 바뀐 세대 = producer 계약대로 **atomic replace**(새 파일 ID). 같은 크기를 제자리에 다시
    # 쓰면 한 시계 tick 안에서 (크기, mtime_ns) 가 첫 세대와 충돌해 캐시된 옛 digest 가 나올 수
    # 있다(W10-A probe 200회 중 116) — 실 스냅샷은 write_json 이 atomic replace 로만 쓰므로 그
    # 경로가 계약이고, 신원의 파일 ID 축이 세대를 가른다.
    changed = tmp_path / "surface_snapshot.json.tmp"
    changed.write_bytes(b'{"a": 2}')
    os.replace(changed, probe)
    assert guard._real_snapshot_fingerprint(probe)[1] != first_digest

    probe.unlink()
    assert guard._real_snapshot_fingerprint(probe) == (None, None)


# ── SH-8.12 그룹 C: KIS 실시간 지수·업종이 **표면까지 실제로 흐르는지** ──────────────────────
# 판정 기준 = "provider 가 존재하는가"가 아니라 "스냅샷/대시보드/해석 입력이 그것을 읽는가".


def test_interpretation_facts_consume_realtime_kr_index():
    """봇 실소비 증명: 해석 브리핑 입력에 실시간 국장 지수가 실제로 들어간다(표시 전용 아님).

    완료봉 기반 ``국면`` 블록과 **분리**돼야 한다 — 나이가 다른 사실을 한 묶음에 넣으면 모델이
    어느 쪽이 지금인지 구분하지 못한다(미국선물 축과 동일 규율).
    """
    from stockbot.analysis.interpretation_brief import _facts_from_snapshot

    snap = {
        "candidates": {"items": [{"symbol": "005930"}],
                       "market_context": {"kospi": {"trend_state": "UP"}}, "news_digest": []},
        "us_market": {},
        "sector_rs": {"sectors": []},
        "kr_index_live": {
            "index": {"rows": [{"name": "종합", "current": 6747.95}],
                      "fetched_at_utc": "2026-06-15T03:00:00+00:00", "blank_reason": None},
            "kosdaq": {"rows": [{"name": "종합", "current": 753.34}],
                       "fetched_at_utc": "2026-06-15T03:00:00+00:00", "blank_reason": None},
            "sectors": {"rows": [], "fetched_at_utc": None, "blank_reason": "x"},
        },
    }
    facts = _facts_from_snapshot(snap)
    assert facts is not None
    live = facts["실시간_국장지수"]
    assert live["값"] == [{"name": "종합", "current": 6747.95}]
    assert live["코스닥"] == [{"name": "종합", "current": 753.34}]
    assert live["관측시각_utc"] == "2026-06-15T03:00:00+00:00"
    assert live["미수신_사유"] is None
    # 완료봉 국면 블록과 **분리**돼 있다(나이 혼동 금지 — 미국선물 축과 동일 규율).
    assert "실시간_국장지수" not in facts["국장_시장국면"]
    assert facts["국장_시장국면"]["코스피"]["trend_state"] == "UP"


def test_interpretation_facts_report_missing_realtime_index_reason():
    """실시간 지수를 못 받으면 사유가 모델 입력에 그대로 간다 — 빈칸을 종가로 메우지 않게."""
    from stockbot.analysis.interpretation_brief import _facts_from_snapshot

    facts = _facts_from_snapshot({
        "candidates": {"items": [{"symbol": "005930"}],
                       "market_context": {"kospi": {"trend_state": "UP"}}, "news_digest": []},
        "us_market": {},
        "sector_rs": {"sectors": []},
        "kr_index_live": {
            "index": {"rows": [], "fetched_at_utc": None, "blank_reason": "KIS quote 자격증명 부재"},
        },
    })
    assert facts["실시간_국장지수"]["값"] == []
    assert facts["실시간_국장지수"]["미수신_사유"] == "KIS quote 자격증명 부재"


# ── SH-8.14-A: 실시간 미국 지수·우량 섹터 (KIS) ────────────────────────────────────────────


def test_interpretation_facts_consume_realtime_us_index_and_sectors():
    """봇 실소비 증명(SH-8.14-A): 해석 브리핑 입력에 실시간 미국 지수·섹터가 실제로 들어간다.

    전일 확정 종가(``전일_미장``)와 **분리**돼야 한다 — 나이가 다른 사실을 한 묶음에 넣으면
    모델이 어느 쪽이 지금인지 구분하지 못한다(미국선물·국장지수 축과 동일 규율).
    """
    from stockbot.analysis.interpretation_brief import _facts_from_snapshot

    facts = _facts_from_snapshot({
        "candidates": {"items": [{"symbol": "005930"}],
                       "market_context": {"kospi": {"trend_state": "UP"}}, "news_digest": []},
        "us_market": {
            "quotes": [{"symbol": "SPY", "current": 742.09}],   # 전일 확정
            "sectors": [{"symbol": "XLK", "change_pct": 1.1}],  # 전일 확정
            "index_live": {"rows": [{"symbol": "SPY", "current": 748.0, "change_pct": 0.8}],
                           "fetched_at_utc": "2026-07-22T05:00:00+00:00", "blank_reason": None},
            "sectors_live": {"rows": [{"symbol": "XLK", "label": "기술", "change_pct": 2.85}],
                             "fetched_at_utc": "2026-07-22T05:00:00+00:00", "blank_reason": None},
        },
        "sector_rs": {"sectors": []},
    })
    assert facts is not None
    idx = facts["실시간_미국지수"]
    assert idx["값"] == [{"symbol": "SPY", "current": 748.0, "change_pct": 0.8}]
    assert idx["관측시각_utc"] == "2026-07-22T05:00:00+00:00"
    assert idx["미수신_사유"] is None
    sec = facts["실시간_미국섹터"]
    assert sec["값"][0]["label"] == "기술"
    assert sec["관측시각_utc"] == "2026-07-22T05:00:00+00:00"
    # 전일 확정 종가와 **키가 분리**돼 있다(나이 혼동 금지).
    assert facts["전일_미장"]["지수"] == [{"symbol": "SPY", "current": 742.09}]
    assert "실시간_미국지수" not in facts["전일_미장"]


def test_interpretation_facts_report_missing_realtime_us_reason():
    """실시간 미장을 못 받으면 사유가 모델 입력에 그대로 간다 — 빈칸을 종가로 메우지 않게."""
    from stockbot.analysis.interpretation_brief import _facts_from_snapshot

    facts = _facts_from_snapshot({
        "candidates": {"items": [{"symbol": "005930"}],
                       "market_context": {"kospi": {"trend_state": "UP"}}, "news_digest": []},
        "us_market": {
            "index_live": {"rows": [], "fetched_at_utc": None,
                           "blank_reason": "KIS quote 자격증명 부재"},
            "sectors_live": {"rows": [], "fetched_at_utc": None,
                             "blank_reason": "KIS quote 자격증명 부재"},
        },
        "sector_rs": {"sectors": []},
    })
    for key in ("실시간_미국지수", "실시간_미국섹터"):
        assert facts[key]["값"] == []
        assert facts[key]["관측시각_utc"] is None
        assert facts[key]["미수신_사유"] == "KIS quote 자격증명 부재"


def test_interpretation_fingerprint_tracks_realtime_us_axes():
    """지문 누락 방지: 실시간 미국 축이 갱신되면 브리핑이 재생성돼야 한다.

    입력에 넣고도 지문에서 빠뜨리면 "넣었는데 반영 안 되는" 상태가 된다(배선 미완료의 전형).
    """
    from stockbot.analysis.interpretation_brief import _fingerprint

    def snap(index_at, sectors_at):
        return {"candidates": {"created_at_utc": "T0"},
                "us_market": {"kst_date": "2026-07-22",
                              "futures_live": {"fetched_at_utc": "2026-07-22T05:00:00+00:00"},
                              "index_live": {"fetched_at_utc": index_at},
                              "sectors_live": {"fetched_at_utc": sectors_at}}}

    base = _fingerprint(snap("2026-07-22T05:00:00+00:00", "2026-07-22T05:00:00+00:00"), "2026-07-22")
    assert base != _fingerprint(
        snap("2026-07-22T05:01:00+00:00", "2026-07-22T05:00:00+00:00"), "2026-07-22")
    assert base != _fingerprint(
        snap("2026-07-22T05:00:00+00:00", "2026-07-22T05:05:00+00:00"), "2026-07-22")
    # 초 단위 변동은 무시한다(분 절삭 — LLM 과호출 방지).
    assert base == _fingerprint(
        snap("2026-07-22T05:00:41+00:00", "2026-07-22T05:00:59+00:00"), "2026-07-22")
