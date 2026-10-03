"""승격(PROMOTE_TO_SWING) 생산자 부재 잠금 — STR-3(단타 폐기) 이후 승격 경로는 생산자 자체가 없다.

구 미장 shadow 성과 reader(9101 데스크, STR-25 삭제)의 promoted_n "축 부재" 주장을 받치던 잠금이다.
"""
from __future__ import annotations


def test_no_promotion_producer_exists_in_us_layer():
    """'축 부재' 주장을 코드로 잠근다 — us_trade 어디에도 승격 생산자가 없다."""
    from pathlib import Path

    root = Path(__file__).resolve().parents[2] / "stockbot"
    sources = [
        p for p in root.rglob("*.py")
        if (p.name.startswith("us_") or (root / "markets" / "us") in p.parents)
        and (root / "surface") not in p.parents  # 표면 리더는 US 파이프라인이 아니다
    ]
    assert sources, "US 소스를 못 찾았다(스캔 vacuous)"

    def _code_lines(path):
        # 주석은 생산자가 아니다 — US 장부의 관리 위임 어댑터는 "PROMOTE_TO_SWING 은 집행 경로가
        # 없다"고 주석으로 적어 두는데, 그 문장이 승격 생산자로 오인되면 이 잠금이 거짓 경보가 된다.
        return "\n".join(
            line.split("#", 1)[0] for line in path.read_text(encoding="utf-8").splitlines()
        )

    offenders = [
        p.name for p in sources
        if "PROMOTE_TO_SWING" in (text := _code_lines(p)) or "MANAGE_DECISION" in text
    ]
    assert offenders == [], (
        f"미장에 승격/관리판정 생산자가 생겼다 — promoted_n 을 축 부재로 두면 안 된다: {offenders}"
    )
    # STR-3(단타 폐기) 이후 승격 경로는 **생산자 자체가 없다** — US 만의 차단 파라미터가 아니라
    # KR ManageParams 에 노브가 존재하지 않는다(구 ``promote_to_swing_enabled=False`` 위임축 삭제).
    # 이게 promoted_n "축 부재" 주장의 현 코드 근거다(US·KR 공통).
    from stockbot.position.models import ManageParams
    from stockbot.position.position_manager import PositionManager

    assert not hasattr(ManageParams(), "promote_to_swing_enabled")
    assert not hasattr(PositionManager, "_maybe_promote")
    from stockbot.position import dynamic_manage

    assert not hasattr(dynamic_manage, "should_promote_to_swing")
