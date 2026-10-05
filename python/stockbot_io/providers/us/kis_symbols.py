"""KIS 해외 시세의 종목 표기 — 마스터·lake id 와 KIS ``SYMB`` 사이의 한 규칙(2026-10-05 실측).

KIS 해외 시세(``HHDFS76240000`` 기간별시세 · 분봉 · 호가)는 클래스 주식을 ``/`` 로 적는다: ``BRK/B`` ·
``HEI/A`` · ``PBR/A``(NYS)가 행을 돌려주고, 마스터 표기 ``BRK.B`` 로 보내면 빈 응답이다 — 매일 수집의
빈 종목 41 이 전부 점 표기였다(``backfill_us_daily`` 진행 파일 2026-10-02). lake·유니버스·러너의 id 는
마스터 표기(``BRK.B``) 그대로 두고, KIS 로 **보내는** ``SYMB`` 만 :func:`kis_symbol` 로 바꾼다. 응답의 행은
다시 마스터 표기로 적고(:func:`master_symbol`), 계보(payload endpoint·source revision)는 보낸 표기를 남긴다.

거래소: 마스터 상장소 → KIS ``EXCD`` 는 NASDAQ→NAS · NYSE→NYS · AMEX→AMS 뿐이다. 그 밖의 상장소(BATS =
Cboe BZX · ARCA)는 상장소 표기만으로 정하지 않는다(``kis_daily`` "거래소를 추측하지 않는다") — 한 종목씩
실측으로 확인한 것만 :data:`VERIFIED_VENUES` 에 둔다.
"""

from __future__ import annotations

#: 상장소 표기만으로는 KIS 코드를 정할 수 없는 종목 중 실측으로 확인한 것 — 종목 → ``EXCD``.
#: CBOE(BATS): 2026-10-05 HHDFS76240000 ``AMS`` 1콜, 5 세션 · 거래대금 있음(4f 승인).
VERIFIED_VENUES: dict[str, str] = {"CBOE": "AMS"}


def kis_symbol(symbol: str) -> str:
    """마스터 표기 → KIS ``SYMB``(클래스 구분자 ``.`` → ``/``). 마스터 표기에 ``/`` 가 있으면 KIS 표기와
    구분할 수 없으므로 :class:`ValueError` — 되돌릴 수 없는 이름을 보내지 않는다."""
    if "/" in symbol:
        raise ValueError(f"{symbol!r}: 마스터 표기에 '/' 가 있다 — KIS 표기와 구분할 수 없다")
    return symbol.replace(".", "/")


def master_symbol(sent: str) -> str:
    """보낸 KIS ``SYMB`` → 마스터 표기(:func:`kis_symbol` 의 역)."""
    return sent.replace("/", ".")


__all__ = ["VERIFIED_VENUES", "kis_symbol", "master_symbol"]
