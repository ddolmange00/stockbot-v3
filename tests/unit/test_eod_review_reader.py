"""S12-a2 장마감 회고 리더 — 생산자 산출 → 표면 투영 계약(offline-honest).

회고 브리핑은 owner 요구(2026-07-22)의 산출인데 그동안 **읽는 표면이 0** 이었다(생산자만 존재).
여기서 잠그는 것: 부재=offline · 손상=broken · 표본 부족(청산 0건)=live+사유 · 최신 선택은
mtime 이 아니라 거래일 · 서술 필드는 passthrough(재작성 0).
"""
from __future__ import annotations

import json
import os
import time
from pathlib import Path

from stockbot.surface.dashboard.eod_review_reader import EodReviewReader

_BRIEF = {
    "kst_date": "2026-09-04",
    "generated_at_utc": "2026-09-05T03:02:26+00:00",
    "model": "gemma4:12b",
    "trade_count": 2,
    "today_review": "S04_swing_breakout 전략으로 189300, 010950 을 청산해 -30,090원 손실.",
    "self_critique": "본전 스톱 이후 재진입 조건을 두지 않아 반납이 컸다.",
    "owner_asks": [{
        "area": "전략",
        "what": "giveback_r 이 큰 구간의 대응 로직 점검",
        "evidence": "010950 giveback_r=0.8102",
        "severity": 0.7,
    }],
    "caveats": "청산 2건 — 일반화 불가.",
}


def _write(path: Path, doc: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(doc, ensure_ascii=False), encoding="utf-8")


def test_missing_directory_is_offline_not_empty_live(tmp_path):
    state = EodReviewReader(tmp_path / "absent").state()
    assert state["available"] is False and state["data_status"] == "offline"
    assert "EOD 배치 미실행" in state["blank_reason"]
    assert state["error"] is None and state["owner_asks"] == []


def test_produced_brief_flips_the_panel_live(tmp_path):
    reader = EodReviewReader(tmp_path)
    assert reader.state()["data_status"] == "offline"

    _write(tmp_path / "KR_eod_review_2026-09-04.json", _BRIEF)
    state = reader.state()
    assert state["available"] is True and state["data_status"] == "live"
    assert state["source_file"] == "KR_eod_review_2026-09-04.json"
    assert state["kst_date"] == "2026-09-04" and state["trade_count"] == 2
    assert state["model"] == "gemma4:12b"
    assert state["today_review"] == _BRIEF["today_review"]      # passthrough(재작성 0)
    assert state["self_critique"] == _BRIEF["self_critique"]
    assert state["owner_asks"] == [{
        "area": "전략",
        "what": "giveback_r 이 큰 구간의 대응 로직 점검",
        "evidence": "010950 giveback_r=0.8102",
        "severity": 0.7,
    }]
    assert state["blank_reason"] is None and state["error"] is None


def test_latest_is_the_trading_date_not_the_mtime(tmp_path):
    """수동 ``--date`` 재실행(과거 날짜)이 최신 브리핑을 밀어내면 화면이 하루 되감긴다."""
    _write(tmp_path / "KR_eod_review_2026-09-04.json", _BRIEF)
    old = dict(_BRIEF, kst_date="2026-08-31", today_review="구 브리핑")
    old_path = tmp_path / "KR_eod_review_2026-08-31.json"
    _write(old_path, old)
    now = time.time()
    os.utime(old_path, (now + 60, now + 60))  # 과거 날짜인데 mtime 은 더 최신

    state = EodReviewReader(tmp_path).state()
    assert state["kst_date"] == "2026-09-04"
    # 파일명 계약을 벗어난 산출물은 최신 후보로 세지 않는다.
    _write(tmp_path / "KR_eod_review_backup.json", dict(_BRIEF, kst_date="2027-01-01"))
    assert EodReviewReader(tmp_path).state()["kst_date"] == "2026-09-04"


def test_empty_sample_day_is_live_with_an_honest_reason(tmp_path):
    """청산 0건 = 생산자 honest blank — broken 으로 오판하지도, 서술을 지어내지도 않는다."""
    _write(tmp_path / "KR_eod_review_2026-09-04.json", {
        "kst_date": "2026-09-04", "trade_count": 0, "model": None,
        "today_review": "", "self_critique": "", "owner_asks": [],
        "caveats": "2026-09-04 청산 거래 0건 — 표본 부족으로 회고 생략",
    })
    state = EodReviewReader(tmp_path).state()
    assert state["data_status"] == "live" and state["trade_count"] == 0
    assert state["today_review"] == "" and state["owner_asks"] == []
    assert "표본 부족" in state["blank_reason"]
    assert "청산 거래 0건" in state["caveats"]
    assert state["error"] is None


def test_corrupt_brief_is_broken_not_offline(tmp_path):
    (tmp_path / "KR_eod_review_2026-09-04.json").write_text("{not json", encoding="utf-8")
    state = EodReviewReader(tmp_path).state()
    assert state["data_status"] == "broken" and state["available"] is False
    assert state["source_file"] == "KR_eod_review_2026-09-04.json"
    assert "손상" in state["error"] and state["blank_reason"] is None

    (tmp_path / "KR_eod_review_2026-09-04.json").write_text("[1, 2]", encoding="utf-8")
    state = EodReviewReader(tmp_path).state()
    assert state["data_status"] == "broken" and "JSON 객체가 아님" in state["error"]


def test_malformed_rows_are_dropped_without_inventing_values(tmp_path):
    _write(tmp_path / "KR_eod_review_2026-09-04.json", dict(
        _BRIEF,
        trade_count="two",                       # 숫자 아님 → None(0 으로 강등 금지)
        owner_asks=["문자열", {"area": "데이터"}],  # 비-dict 는 버리고 결손 필드는 빈 값
    ))
    state = EodReviewReader(tmp_path).state()
    assert state["trade_count"] is None
    assert state["owner_asks"] == [
        {"area": "데이터", "what": "", "evidence": "", "severity": None}
    ]
