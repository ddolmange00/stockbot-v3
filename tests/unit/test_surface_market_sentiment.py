"""W13 — surface ``market_sentiment`` 섹션(AAII 주간 설문 · SPY put/call) 판독 계약 잠금.

실사고: 두 생산자(``trade/observe/providers/aaii_sentiment.py`` ·
``us_trade/observe/providers/alpha_vantage.py``)가 관측 파일을 쓰고 있었는데 surface 섹션도 desk
API 도 그 파일을 **한 번도 읽지 않았다**(소비자 배선 0). 이 파일은 그 배선의 계약을 잠근다.

원칙:
  * 관측 payload 는 **생산자 writer 를 tmp_path 에서 실제로 돌려** 만든다(손으로 지은 dict 는
    생산자 형상이 바뀌어도 green 이라 계약을 못 지킨다). put/call fixture 는 발행처 실응답이고
    세션 날짜만 시험 시점으로 치환한다(치환 지점은 :func:`_spy_payload` 한 곳).
  * 판독은 **파일뿐**이다 — 네트워크·자격증명·주문 0. 실 ``data/`` 는 만지지 않는다(tmp_path 만).
  * 값이 없으면 지어내지 않고 사유가 남는다. "부재"와 "손상"과 "스키마 불일치"는 서로 다른 사유다.

분기표(원칙 H): (AAII 정상·부재·손상·스키마불일치·행없음) × (put/call 정상·부재·심볼미수집·
세션미확정·창밖) × 신선도 경계(AAII 8일 = 생산자 FACTS_STALE_AFTER_DAYS · put/call 완료 2세션) × 섹션 조립·health 봉투 ·
스키마 상수 동일성 · 봇-off 미러 형상.
"""
from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path

import pytest

from stockbot.markets.us.sources import aaii_sentiment as aaii
from stockbot.markets.us.sources import alpha_vantage as av
from stockbot.shared.paths import aaii_sentiment_path, alpha_vantage_state_path
from stockbot.shared.utils.atomic_json import write_json
from stockbot.shared.utils.env_loader import Settings
from stockbot.surface import surface_export

_FIXTURES = Path(__file__).resolve().parents[1] / "fixtures"
_AAII_PAGE = _FIXTURES / "aaii_sentiment_past_results_2026_09_05.html"
_SPY_PUT_CALL = _FIXTURES / "alpha_vantage_put_call_ratio_spy_latest.json"
_IBM_PUT_CALL = _FIXTURES / "alpha_vantage_put_call_ratio_ibm_2026_03_12.json"

#: 수집 시점(둘 다 이 시각에 관측된 것으로 쓴다). AAII fixture 의 최신 설문 = 2026-09-02.
_COLLECTED_AT = datetime(2026, 9, 5, 12, 0, tzinfo=UTC)
#: put/call 관측 세션(금). 다음 월요일 2026-09-07 은 Labor Day 휴장이라 세션 수 계산이 달력이
#: 아니라 **거래일**을 세는지가 여기서 드러난다.
_SESSION = "2026-09-04"
#: 판독 시각 — 완료 세션 09-08(화) 1개만 지난 시점(ET 17:00).
_NOW = datetime(2026, 9, 8, 21, 0, tzinfo=UTC)
_FAKE_KEY = "FAKE_TEST_KEY_0123456789"


def _spy_payload(session: str = _SESSION) -> dict:
    """발행처 실응답(SPY) + 세션 날짜만 치환.

    원문은 ``date`` 를 안 보낸 회차라 echo 가 문자열 ``"latest"`` 다(PIT 반례로 보존된 fixture).
    세션이 확정된 회차의 형상은 같은 응답의 ``date`` 만 날짜로 바뀐 것이므로 여기서만 치환한다.
    """
    payload = json.loads(_SPY_PUT_CALL.read_text(encoding="utf-8"))
    payload["date"] = session
    return payload


def _write_aaii(observe_dir: Path, *, now: datetime = _COLLECTED_AT) -> dict:
    """생산자 writer 를 실제로 실행해 관측 파일을 만든다(네트워크는 주입된 fetch 로 대체)."""
    html = _AAII_PAGE.read_text(encoding="utf-8", errors="replace")
    result = aaii.refresh_aaii_sentiment(
        observe_dir,
        now=now,
        enabled=True,
        config=aaii.AaiiSentimentConfig(fetch_text=lambda _url: html),
    )
    assert result["status"] == "OK", result
    return result


def _write_put_call(
    us_state_dir: Path, *, payload: dict | None = None, session: str | None = _SESSION,
    symbols: tuple[str, ...] = ("SPY",), now: datetime = _COLLECTED_AT,
) -> dict:
    body = payload if payload is not None else _spy_payload()
    config = av.AlphaVantageConfig(
        api_key=_FAKE_KEY,
        fetch_json=lambda _fn, _params: body,
        put_call_symbols=symbols,
        put_call_session_date=session,
    )
    result = av.refresh_put_call_ratio(us_state_dir, config=config, now=now)
    assert result["status"] == "OK", result
    return result


def _read(tmp_path: Path, *, now: datetime = _NOW) -> dict:
    return surface_export._read_market_sentiment(
        tmp_path / "observe", tmp_path / "us" / "state", now=now
    )


# ── 1. 두 관측이 다 있는 LIVE 경로 ────────────────────────────────────────────────


def test_both_observations_project_live_values(tmp_path: Path) -> None:
    _write_aaii(tmp_path / "observe")
    _write_put_call(tmp_path / "us" / "state")

    section = _read(tmp_path)

    assert section["schema_version"] == "market_sentiment.v1"
    assert section["status"] == "LIVE"
    assert section["blank_reason"] is None
    # 섹션 as-of = 두 관측 갱신 시각 중 최신(판독 시각이 아니다).
    assert section["as_of"] == "2026-09-05T12:00:00Z"

    payload = aaii.load_aaii_sentiment(tmp_path / "observe")
    latest = payload["latest"]
    assert section["aaii"] == {
        "week_ending": "2026-09-02",
        "bullish": latest["bullish_pct"],
        "neutral": latest["neutral_pct"],
        "bearish": latest["bearish_pct"],
        "bull_bear_spread": latest["bull_bear_spread"],
        # 생산자가 역발상 라벨을 만들지 않는다(UNMEASURED_PRIOR) — 여기서 지어내지 않는다.
        "regime": None,
        "status": "LIVE",
        "blank_reason": None,
        "source": "aaii_sentiment.v1",
    }

    put_call = section["put_call"]
    assert put_call["status"] == "LIVE" and put_call["blank_reason"] is None
    assert put_call["symbol"] == "SPY" and put_call["session_date"] == _SESSION
    assert put_call["ratio_full_chain"] == 1.21
    assert put_call["source"] == "alpha_vantage_put_call_ratio.v1"
    # 만기별 행은 (expiration, ratio) 로 재명명되며 생산자 행 수를 그대로 보존한다.
    stored = json.loads(
        alpha_vantage_state_path(tmp_path / "us" / "state", "put_call_ratio").read_text(
            encoding="utf-8"
        )
    )["symbols"]["SPY"]
    assert len(put_call["by_expiration"]) == stored["expiration_count"]
    assert put_call["by_expiration"][0] == {
        "expiration": stored["by_expiration"][0]["date"],
        "ratio": stored["by_expiration"][0]["value"],
    }


# ── 2. 한쪽만 있음 = DEGRADED(빠진 쪽의 사유가 남는다) ─────────────────────────────


def test_only_aaii_present_is_degraded_with_a_put_call_reason(tmp_path: Path) -> None:
    _write_aaii(tmp_path / "observe")

    section = _read(tmp_path)

    assert section["status"] == "DEGRADED"
    assert section["aaii"]["status"] == "LIVE"
    put_call = section["put_call"]
    assert put_call["status"] == "MISSING"
    assert put_call["ratio_full_chain"] is None and put_call["by_expiration"] == []
    # 사유는 "무엇이 없고 누가 만드는가"를 말한다(빈칸을 조용히 0 으로 강등하지 않는다).
    assert "_run_alpha_vantage_daily_once" in put_call["blank_reason"]
    assert put_call["blank_reason"] in section["blank_reason"]


def test_only_put_call_present_is_degraded_with_an_aaii_reason(tmp_path: Path) -> None:
    _write_put_call(tmp_path / "us" / "state")

    section = _read(tmp_path)

    assert section["status"] == "DEGRADED"
    assert section["put_call"]["status"] == "LIVE"
    assert section["aaii"]["status"] == "MISSING"
    reason = section["aaii"]["blank_reason"]
    assert "분석 워커" in reason and "요청사항" in reason      # 누가 만들고 무엇이 막는지
    # 사용자 화면 문장 규약: 운영 식별자(함수명·env 플래그·경로) 0.
    assert "_run_" not in reason and "_ENABLED" not in reason and "/" not in reason


# ── 3. 둘 다 없음 = MISSING(형상은 유지된다) ──────────────────────────────────────


def test_no_observation_is_missing_and_keeps_the_shape(tmp_path: Path) -> None:
    section = _read(tmp_path)

    assert section["status"] == "MISSING"
    assert set(section) == {
        "schema_version", "as_of", "status", "blank_reason", "aaii", "put_call"
    }
    assert section["as_of"] is None
    for block in (section["aaii"], section["put_call"]):
        assert block["status"] == "MISSING"
        assert block["blank_reason"]
    # 두 사유가 모두 섹션 사유에 실린다 — 하나만 남으면 화면이 나머지 축을 영영 모른다.
    assert section["aaii"]["blank_reason"] in section["blank_reason"]
    assert section["put_call"]["blank_reason"] in section["blank_reason"]


def test_missing_section_still_carries_the_numeric_keys(tmp_path: Path) -> None:
    """뮤테이션 가드 — 파일이 없을 때 빈 dict(또는 키 없는 블록)를 내면 여기서 red.

    화면은 ``undefined`` 와 "관측이 없다"를 구분하지 못한다. 키는 항상 있고 값만 None 이다.
    """
    section = _read(tmp_path)

    assert set(section["aaii"]) == {
        "week_ending", "bullish", "neutral", "bearish", "bull_bear_spread", "regime",
        "status", "blank_reason", "source",
    }
    assert set(section["put_call"]) == {
        "session_date", "symbol", "ratio_full_chain", "by_expiration",
        "status", "blank_reason", "source",
    }
    assert all(section["aaii"][key] is None for key in ("bullish", "bearish", "week_ending"))
    assert section["put_call"]["symbol"] == "SPY"  # 어떤 심볼을 못 찾았는지는 사라지지 않는다


# ── 4. 신선도 경계 ───────────────────────────────────────────────────────────────


@pytest.mark.parametrize(
    ("now", "expected"),
    [
        (datetime(2026, 9, 10, 12, 0, tzinfo=UTC), "LIVE"),   # 정확히 8일 = 기준 이내(생산자 상수)
        (datetime(2026, 9, 11, 12, 0, tzinfo=UTC), "STALE"),  # 9일 = 사실 시트와 같은 날 STALE
    ],
)
def test_aaii_staleness_boundary_is_the_producer_constant(tmp_path: Path, now, expected) -> None:
    _write_aaii(tmp_path / "observe")

    block = _read(tmp_path, now=now)["aaii"]

    assert block["status"] == expected
    # 값은 STALE 이어도 사라지지 않는다 — 나이를 사유로 말하고 화면이 판단한다.
    assert block["week_ending"] == "2026-09-02" and block["bullish"] is not None
    if expected == "STALE":
        assert "9일 전" in block["blank_reason"]
    else:
        assert block["blank_reason"] is None


@pytest.mark.parametrize(
    ("now", "expected"),
    [
        # 09-04(금) 이후 완료 세션: 09-07 은 Labor Day 휴장이라 세지 않는다.
        (datetime(2026, 9, 9, 21, 0, tzinfo=UTC), "LIVE"),   # 09-08·09-09 = 2세션(기준 이내)
        (datetime(2026, 9, 10, 21, 0, tzinfo=UTC), "STALE"),  # +09-10 = 3세션 초과
    ],
)
def test_put_call_staleness_counts_completed_us_sessions(tmp_path: Path, now, expected) -> None:
    _write_put_call(tmp_path / "us" / "state")

    block = _read(tmp_path, now=now)["put_call"]

    assert block["status"] == expected
    assert block["ratio_full_chain"] == 1.21  # STALE 이어도 값과 세션은 남는다
    assert block["session_date"] == _SESSION
    if expected == "STALE":
        assert "완료 세션이 3개" in block["blank_reason"]


def test_put_call_far_past_session_is_stale_without_counting(tmp_path: Path) -> None:
    """창(30일) 밖 관측 = 세션 수가 아니라 날짜로 읽는다(일간 슬롯이 멈춘 상태)."""
    _write_put_call(tmp_path / "us" / "state")

    block = _read(tmp_path, now=datetime(2026, 12, 1, 21, 0, tzinfo=UTC))["put_call"]

    assert block["status"] == "STALE"
    assert "창 밖" in block["blank_reason"]


def test_unresolved_publisher_session_is_never_live(tmp_path: Path) -> None:
    """발행처가 날짜 대신 ``"latest"`` 를 echo 한 회차 — as-of 를 모르면 LIVE 라 하지 않는다."""
    _write_put_call(
        tmp_path / "us" / "state",
        payload=json.loads(_SPY_PUT_CALL.read_text(encoding="utf-8")),
        session=None,
    )

    block = _read(tmp_path)["put_call"]

    assert block["status"] == "STALE"
    assert block["session_date"] is None
    assert block["ratio_full_chain"] == 1.21
    assert "latest" in block["blank_reason"]


# ── 5. 손상·불일치·심볼 미수집 ────────────────────────────────────────────────────


def test_damaged_files_are_not_folded_into_absence(tmp_path: Path) -> None:
    aaii_path = aaii_sentiment_path(tmp_path / "observe")
    aaii_path.parent.mkdir(parents=True, exist_ok=True)
    aaii_path.write_text("{ this is not json", encoding="utf-8")
    pc_path = alpha_vantage_state_path(tmp_path / "us" / "state", "put_call_ratio")
    pc_path.parent.mkdir(parents=True, exist_ok=True)
    pc_path.write_text("{ broken", encoding="utf-8")

    section = _read(tmp_path)

    assert section["status"] == "MISSING"
    for block in (section["aaii"], section["put_call"]):
        assert "읽지 못했다" in block["blank_reason"]


def test_foreign_schema_is_refused_with_a_named_reason(tmp_path: Path) -> None:
    write_json(aaii_sentiment_path(tmp_path / "observe"), {"schema": "aaii_sentiment.v0"})
    write_json(
        alpha_vantage_state_path(tmp_path / "us" / "state", "put_call_ratio"),
        {"schema": "alpha_vantage_put_call_ratio.v0", "symbols": {"SPY": {}}},
    )

    section = _read(tmp_path)

    assert "스키마 불일치" in section["aaii"]["blank_reason"]
    assert "스키마 불일치" in section["put_call"]["blank_reason"]
    assert section["put_call"]["ratio_full_chain"] is None


def test_symbol_not_collected_is_reported_as_missing_not_zero(tmp_path: Path) -> None:
    """IBM 만 수집된 회차 — SPY 행이 없으면 비율 0 이 아니라 "수집되지 않았다"이다."""
    _write_put_call(
        tmp_path / "us" / "state",
        payload=json.loads(_IBM_PUT_CALL.read_text(encoding="utf-8")),
        session="2026-03-12",
        symbols=("IBM",),
    )

    block = _read(tmp_path)["put_call"]

    assert block["status"] == "MISSING"
    assert block["ratio_full_chain"] is None
    assert "SPY" in block["blank_reason"]


# ── 6. 스키마 상수 동일성(로컬 사본 드리프트 락) ────────────────────────────────────


def test_local_schema_constants_match_the_producers() -> None:
    """``stockbot/infra`` 는 ``us_trade`` 를 import 하지 않으므로 값을 복제한다 — 갈리면 여기서 red."""
    assert surface_export._PUT_CALL_SCHEMA == av.ALPHA_VANTAGE_PUT_CALL_SCHEMA
    assert surface_export.AAII_SENTIMENT_SCHEMA == aaii.AAII_SENTIMENT_SCHEMA


def test_surface_export_does_not_import_the_us_core() -> None:
    """KR 러너의 표면 export 가 미장 코어를 끌어오면 프로세스 경계가 흐려진다(직접 import 락)."""
    import ast

    source = Path(surface_export.__file__).read_text(encoding="utf-8")
    modules: list[str] = []
    for node in ast.walk(ast.parse(source)):
        if isinstance(node, ast.Import):
            modules += [alias.name for alias in node.names]
        elif isinstance(node, ast.ImportFrom) and node.module:
            modules.append(node.module)
    assert not [m for m in modules if m == "us_trade" or m.startswith("us_trade.")]


# ── 7. 스냅샷 조립·health 봉투·봇-off 미러 ─────────────────────────────────────────


def _settings(tmp_path: Path) -> Settings:
    return Settings(
        {
            "TRADE_MODE": "shadow",
            "DATA_STATE_DIR": str(tmp_path / "state"),
            "DATA_LEDGER_DIR": str(tmp_path / "logs"),
            "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
            "DATA_LEARNING_DIR": str(tmp_path / "learning"),
            "SCAN_MARKET": "KR",
        },
        source="test",
    )


def test_snapshot_carries_the_section_and_an_honest_health(tmp_path: Path) -> None:
    """섹션이 **실제 스냅샷에** 실리고, 관측이 없으면 health 가 LIVE 라 거짓말하지 않는다."""
    snapshot = surface_export.build_surface_snapshot(
        _settings(tmp_path), now=_NOW, allow_network_enrichment=False,
    )

    section = snapshot["market_sentiment"]
    assert "market_sentiment" in surface_export._SURFACE_SECTION_KEYS
    assert section["status"] == "MISSING"
    assert snapshot["section_health"]["market_sentiment"] == "UNSUPPORTED"
    assert section["error_code"] == "SECTION_UNSUPPORTED"
    # 브리핑 투영(/api/desk/briefing)도 이 섹션을 싣는다 — 아니면 브리핑 화면만 조용히 빈다.
    assert "market_sentiment" in surface_export.build_briefing_surface_projection(snapshot)


def test_snapshot_reads_the_us_root_beside_the_state_root(tmp_path: Path) -> None:
    """미장 관측 경로는 ``us_context_roots`` 파생(``<data>/us/state``) 하나로만 해석된다."""
    _write_put_call(tmp_path / "us" / "state")
    _write_aaii(tmp_path / "observe")

    snapshot = surface_export.build_surface_snapshot(
        _settings(tmp_path), now=_NOW, allow_network_enrichment=False,
    )

    section = snapshot["market_sentiment"]
    assert section["status"] == "LIVE"
    assert section["put_call"]["ratio_full_chain"] == 1.21
    assert section["aaii"]["week_ending"] == "2026-09-02"
    assert snapshot["section_health"]["market_sentiment"] == "LIVE"


def test_degraded_section_is_partial_not_live(tmp_path: Path) -> None:
    _write_aaii(tmp_path / "observe")

    snapshot = surface_export.build_surface_snapshot(
        _settings(tmp_path), now=_NOW, allow_network_enrichment=False,
    )

    assert snapshot["market_sentiment"]["status"] == "DEGRADED"
    assert snapshot["section_health"]["market_sentiment"] == "PARTIAL"


def test_bot_off_mirror_keeps_the_two_blocks_with_reasons(tmp_path: Path) -> None:
    """봇-off 화면(스냅샷 부재)도 두 축의 자리와 사유를 읽는다 — 섹션이 사라지지 않는다."""
    from stockbot.surface.dashboard.surface_reader import SurfaceReader

    mirror = SurfaceReader(tmp_path / "nope.json").state()["market_sentiment"]
    produced = _read(tmp_path)

    assert set(produced) - set(mirror) == set()
    assert set(produced["aaii"]) == set(mirror["aaii"])
    assert set(produced["put_call"]) == set(mirror["put_call"])
    assert mirror["status"] == "MISSING"
    assert mirror["aaii"]["blank_reason"] and mirror["put_call"]["blank_reason"]
