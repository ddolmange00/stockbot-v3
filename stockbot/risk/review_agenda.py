"""STR-5 회고 의제 원장 — 자본보존 한도가 **차단이 아니라 경고**로 발화한 사건의 durable 기록.

`STRATEGY.md` §8 은 두 한도를 서로 다른 어휘로 규정한다.

* **누적 DD 8%** — "차단이 아니라 경고 + 다음 주 회고 강제 의제. 신규 진입 사이징 0.5×"
* **일손실 2%** — "당일 신규 진입 정지 + 텔레그램 경고 + 회고 항목 자동 생성"

둘 다 **회고 항목이 자동으로 생겨야** 한다. 경고를 로그·텔레그램으로만 흘리면 그 주 회고(§13)가
"무엇을 되짚어야 하나"를 원장에서 재구성할 수 없다(로그는 retention 대상, 텔레그램은 원장이 아니다).
이 모듈은 그 공백만 메운다 — 타입 있는 record 스키마 + fail-soft 일자파티션 jsonl sink.

**소비자**: 주간 회고(STR-8, 미배선). 이 슬라이스는 **생산까지만** 소유한다 — 소비자가 붙기 전까지
원장은 읽히지 않지만, 경고가 난 순간의 사실을 남겨두지 않으면 사후에 만들 수 없는 값이다.

**trade-inert**: 진입·청산·사이징 판정에 이 원장의 값이 들어가지 않는다. 기록 실패(디스크 오류)는
절대 전파하지 않는다 — 측정 sink 가 매매 루프를 죽이면 안 된다(``deny_ledger`` 동형 규약).

**에피소드 단위**: 같은 breach 가 매 틱 재평가돼도 원장에는 **1건**만 쌓인다(:meth:`record_once`).
해소되면 :meth:`clear` 로 kind 를 놓아주고, 재발은 새 에피소드로 다시 기록한다 — shadow
``ShadowBook._capital_halt_note`` 의 would-have-halted 에피소드 규약과 같은 축이다.
"""
from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path
from typing import Any

from stockbot.shared.paths import review_agenda_log_path
from stockbot.shared.utils.log_partition import append_dated_jsonl
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import utc_now_iso

log = get_logger(__name__)

SCHEMA_VERSION = "review_agenda.v1"

#: §8 의 두 자본보존 한도 + §7-2 실적 당일 재평가. 이 밖의 어휘는 fail-loud — 원장의 kind 축이
#: 오타로 갈라지면 회고가 "DD 경고 N건"을 셀 수 없다.
KIND_CUMULATIVE_DRAWDOWN = "cumulative_drawdown"
KIND_DAILY_LOSS = "daily_loss"
#: STR-10(`STRATEGY.md` §7-2): 보유 종목 실적 발표일 당일 강제 재평가 의제. 한도 breach 가 아니라
#: **캘린더 사건**이라 ``value_pct``/``limit_pct`` 는 0 이고 종목은 ``detail`` 이 싣는다 —
#: 이 원장의 축은 "무엇을 회고에서 다시 볼 것인가" 하나다(사건 종류별로 원장을 나누지 않는다).
KIND_EARNINGS_REVIEW = "earnings_review"
REVIEW_AGENDA_KINDS = (KIND_CUMULATIVE_DRAWDOWN, KIND_DAILY_LOSS, KIND_EARNINGS_REVIEW)

#: 원장 행의 생산 레인. live order 러너와 shadow 는 같은 스키마·다른 레인이라 회고가 둘을 섞지 않는다.
#: 생산자: ``order`` = KR ``app.runtime.order_loop`` + US ``app.us_order_runner`` ·
#: ``shadow`` = ``app.runtime.shadow_lifecycle.ShadowBook._capital_halt_note`` ·
#: ``calendar`` = ``analysis.holding_events``(실적 당일 재평가 — 매매 루프 밖 일 배치).
SOURCE_ORDER = "order"
SOURCE_SHADOW = "shadow"
SOURCE_CALENDAR = "calendar"
SOURCES = (SOURCE_ORDER, SOURCE_SHADOW, SOURCE_CALENDAR)


@dataclass(frozen=True)
class ReviewAgendaRecord:
    """회고 의제 1건(순수·trade-inert).

    ``value_pct`` = 발화 시점 실측(DD 는 고점 대비 양수 %, 일손실은 NAV 대비 음수 %),
    ``limit_pct`` = 그때 적용된 한도. 둘을 같이 남겨야 사후에 "한도가 얼마였나"를 env 추측 없이 읽는다.
    """

    kind: str
    source: str
    value_pct: float
    limit_pct: float
    trading_date: str
    detail: str = ""
    #: 종목 사건(``earnings_review``)의 대상 종목. 한도 breach 축은 포트폴리오 사건이라 비운다.
    #: 원장 dedup 이 이 필드를 읽는다 — ``detail`` 문자열 부분일치로 종목을 가르면 다른 종목·다른
    #: 분기의 행이 서로를 지운다.
    symbol: str = ""

    def __post_init__(self) -> None:
        if self.kind not in REVIEW_AGENDA_KINDS:
            raise ValueError(
                f"ReviewAgendaRecord.kind must be one of {REVIEW_AGENDA_KINDS}, got {self.kind!r}"
            )
        if self.source not in SOURCES:
            raise ValueError(
                f"ReviewAgendaRecord.source must be one of {SOURCES}, got {self.source!r}"
            )

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": SCHEMA_VERSION,
            "kind": self.kind,
            "source": self.source,
            "value_pct": round(float(self.value_pct), 4),
            "limit_pct": round(float(self.limit_pct), 4),
            "trading_date": self.trading_date,
            "detail": self.detail,
            "symbol": self.symbol,
        }


class ReviewAgendaLedger:
    """일자파티션 jsonl sink + 에피소드 dedup. 기록 실패는 로그만 남기고 삼키지 않는다(경고 후 계속).

    ``log_dir`` = 이미 해소된 mode 파티션 log_dir(``entry_deny.jsonl``·``risk_score.jsonl`` 형제) —
    파티션 firewall 을 그대로 승계한다.
    """

    def __init__(self, log_dir: str | Path) -> None:
        self._base = review_agenda_log_path(log_dir)
        self._active: set[str] = set()

    @property
    def active_kinds(self) -> frozenset[str]:
        """현재 미해소 에피소드의 kind 집합(관측용)."""
        return frozenset(self._active)

    def record_once(self, record: ReviewAgendaRecord) -> bool:
        """에피소드 시작이면 원장에 append 하고 True, 이미 진행 중인 에피소드면 False(무기록).

        반환값이 곧 "이번이 첫 발화인가"라 호출부가 경고 fan-out 을 같은 축으로 dedup 할 수 있다.
        디스크 오류로 append 가 실패해도 에피소드는 연 것으로 취급한다 — 실패한 기록을 매 틱
        재시도하면 로그가 폭주하고, 누락 사실은 아래 ``review_agenda_write_failed`` 로 드러난다.
        """
        if record.kind in self._active:
            return False
        self._active.add(record.kind)
        payload = {"at_utc": utc_now_iso(), **record.to_dict()}
        try:
            append_dated_jsonl(self._base, payload)
        # 포획 범위는 Exception 전체다: 디스크(OSError) 말고도 직렬화(TypeError)·경로 조립
        # (ValueError)로 터질 수 있는데, **측정 sink 의 실패가 매매 루프를 죽이면 안 된다**
        # (deny_ledger 동형 규약). 실패 사실은 아래 CRITICAL 이 남긴다.
        except Exception as exc:
            log.error(
                "review_agenda_write_failed",
                extra={"kind": record.kind, "path": str(self._base), "error": repr(exc)},
            )
        else:
            log.warning("review_agenda_recorded", extra=record.to_dict())
        return True

    def clear(self, kind: str) -> None:
        """한도 아래로 회복 — 다음 breach 는 새 에피소드가 된다."""
        self._active.discard(kind)


__all__ = [
    "KIND_CUMULATIVE_DRAWDOWN",
    "KIND_DAILY_LOSS",
    "KIND_EARNINGS_REVIEW",
    "REVIEW_AGENDA_KINDS",
    "SCHEMA_VERSION",
    "SOURCES",
    "SOURCE_CALENDAR",
    "SOURCE_ORDER",
    "SOURCE_SHADOW",
    "ReviewAgendaLedger",
    "ReviewAgendaRecord",
]
