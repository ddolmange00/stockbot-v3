"""env 계약 감사(`scripts/audit_env_contract.py`)가 **실제 결함을 잡는지** 증명한다.

배경 = SH-8.13 실사고: `KOSDAQ_INDEX_ISCD=1001` 이 앞 변수와 같은 줄에 붙어 파싱되지 않았고,
그 결과 KOSDAQ regime feed 가 조용히 꺼져 코스닥 종목이 코스피 레짐으로 판정됐다. 아무도 몰랐다.

이 테스트는 **감사 도구 자체가 거짓 통과하지 않음**을 못박는다 — 결함 픽스처에서 반드시 실패(1)를,
정상 픽스처에서 반드시 통과(0)를 내야 한다. 도구가 항상 0 을 내면 없느니만 못하다.
"""
from __future__ import annotations

import importlib.util
from pathlib import Path

_SPEC = importlib.util.spec_from_file_location(
    "audit_env_contract",
    Path(__file__).resolve().parents[2] / "scripts" / "audit_env_contract.py",
)
assert _SPEC and _SPEC.loader
_MOD = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(_MOD)


def _write(tmp_path: Path, body: str) -> str:
    p = tmp_path / "probe.env"
    p.write_text(body, encoding="utf-8")
    return str(p)


def test_붙어있는_키를_결함으로_잡는다(tmp_path, capsys):
    """SH-8.13 재현: 한 줄에 두 키 → 뒤쪽이 먹힘."""
    env = _write(tmp_path, "KIS_ENV=paper\nSIM_FIN_API_KEY=abc KOSDAQ_INDEX_ISCD=1001\n")

    assert _MOD.audit(env) == 1

    out = capsys.readouterr().out
    assert "KOSDAQ_INDEX_ISCD" in out
    assert "SIM_FIN_API_KEY" in out


def test_정상_파일은_통과한다(tmp_path):
    """줄이 제대로 나뉘면 결함 0 — 도구가 아무거나 결함이라 하지 않는다."""
    env = _write(tmp_path, "KIS_ENV=paper\nSIM_FIN_API_KEY=abc\nKOSDAQ_INDEX_ISCD=1001\n")

    assert _MOD.audit(env) == 0


def test_값_안의_KEY_문자열은_거짓양성이_아니다(tmp_path):
    """URL 쿼리스트링 등 값 내부의 `KEY=` 를 선언으로 오인하면 실결함이 노이즈에 묻힌다.

    실제로 최초 구현이 이걸 결함으로 잡아 2건을 보고했으나 1건은 거짓 양성이었다.
    """
    env = _write(tmp_path, "SOME_URL=https://x.test/q?API_KEY=zzz&B=1\n")

    assert _MOD.audit(env) == 0


def test_주석과_빈줄은_무시한다(tmp_path):
    env = _write(
        tmp_path,
        "# KOSDAQ_INDEX_ISCD=1001 은 예시 주석 — UTF-8 Windows 감사\n\nKIS_ENV=paper\n",
    )

    assert _MOD.audit(env) == 0


def test_없는_파일은_실패로_보고한다(tmp_path):
    assert _MOD.audit(str(tmp_path / "없음.env")) == 1


def test_값은_출력하지_않는다(tmp_path, capsys):
    """비밀 유출 방지 — 감사 출력에 값이 절대 섞이면 안 된다(보안 red line)."""
    secret = "SUPER_SECRET_VALUE_9271"
    env = _write(tmp_path, f"KIS_ENV=paper\nSIM_FIN_API_KEY={secret} KOSDAQ_INDEX_ISCD=1001\n")

    _MOD.audit(env)

    assert secret not in capsys.readouterr().out
