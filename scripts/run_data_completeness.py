#!/usr/bin/env python3
"""DAT-0 데이터 완결성 리포트 — 요구 입력표 × 최근 N 거래일, 가동 생산자의 lake·런타임 산출물(읽기 전용).

`PLAN.md` BP-2 의 완성 기준("완결성 리포트 결손 0")을 사람이 문서로 세지 않고 코드가 세게 하는 자리다.
조립·판정은 전부 ``stockbot.learning.measurement.data_completeness.build_data_completeness`` 가 소유한다.

입력은 이미 있는 lake(``data/lake/canonical`` · ``data/lake/features``)와, 배포 인자를 주면 Rust 러너의
``runtime.sqlite``(``mode=ro``)다. 네트워크·LLM 호출 0, 어떤 판정도 바꾸지 않는다(측정 부산물).
2026-10-04 전에는 퇴역한 구 스캔의 후보 파일과 구 거래 원장을 쟀다(요구 입력표 머리말 참조).

일 1회(시장별):
  .venv/bin/python scripts/run_data_completeness.py --market KR \\
      [--runtime-state C:/stock/state --shadow-config C:/stock/deploy/shadow_config.json]
패키지 요구 절(DAT-14): 기본 = ``package_requirements.DEFAULT_PACKAGES``, ``--package ID@VERSION`` 로 바꾼다.
산출 없이 표준출력만:
  .venv/bin/python scripts/run_data_completeness.py --market US --dry-run
"""
from __future__ import annotations

import argparse
import sys
from datetime import datetime
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
for _path in (_REPO / "python", _REPO):
    if str(_path) not in sys.path:
        sys.path.insert(0, str(_path))

from stockbot.learning.measurement.data_completeness import (  # noqa: E402
    DEFAULT_SESSIONS,
    StockcoreProbe,
    build_data_completeness,
    format_completeness_summary,
)
from stockbot.learning.measurement.package_requirements import DEFAULT_PACKAGES  # noqa: E402
from stockbot.markets.kr.calendar.market_session import KST as _KST  # noqa: E402
from stockbot.shared.paths import (  # noqa: E402
    data_completeness_dir,
    resolve_learning_dir,
)
from stockbot.shared.us_paths import US_DATA_LEARNING_DIR  # noqa: E402
from stockbot.shared.utils.atomic_json import write_json  # noqa: E402
from stockbot.shared.utils.env_loader import Settings, load_env  # noqa: E402


def _settings() -> Settings:
    """저장소 ``.env`` 가 있으면 로드, 없으면 기본값 — 데스크·다른 배치 래퍼와 같은 규약."""
    env_path = _REPO / ".env"
    return load_env(env_path) if env_path.exists() else Settings({}, source="<defaults>")


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description="DAT-0 요구 입력 채움률 리포트")
    p.add_argument("--market", default="KR", choices=("KR", "US"))
    p.add_argument("--sessions", type=int, default=DEFAULT_SESSIONS, help=f"관측 창(거래일, 기본 {DEFAULT_SESSIONS})")
    p.add_argument("--lake-root", default=str(_REPO / "data" / "lake" / "canonical"))
    p.add_argument("--features-root", default=str(_REPO / "data" / "lake" / "features"))
    p.add_argument("--runtime-state", default=None, help="Rust 러너 상태 폴더(runtime.sqlite) — 러너 축")
    p.add_argument(
        "--shadow-config", action="append", default=[],
        help="러너 배포 설정(shadow_config.v1, 여러 번) — 종목 → 시장 귀속",
    )
    p.add_argument(
        "--package", action="append", default=None,
        help=f"패키지 요구 절이 읽는 패키지(ID@VERSION 또는 strategy.toml, 여러 번) — 기본 {', '.join(DEFAULT_PACKAGES)}",
    )
    p.add_argument("--no-package", action="store_true", help="패키지 요구 절 없이(가동 생산자 축만)")
    p.add_argument("--readiness-bin", default=None,
                   help="패키지 준비도 탐침(stock-research) — 옵트인: 주지 않으면 not_measured(보통 C:\\stock\\bin\\stock-research.exe)")
    p.add_argument("--readiness-scratch", default=None,
                   help="탐침 상태 폴더를 만들 곳(끝나면 지움) — 기본 시스템 임시 폴더")
    p.add_argument("--learning-dir", default=None, help="미지정=시장별 기본")
    p.add_argument("--out-dir", default=None, help="산출 디렉터리 오버라이드(미지정=<learning>/data_completeness)")
    p.add_argument("--dry-run", action="store_true", help="파일을 쓰지 않고 요약만 출력")
    args = p.parse_args(argv)

    if args.market == "US":
        learning_dir = args.learning_dir or str(_REPO / US_DATA_LEARNING_DIR)
    else:
        learning_dir = args.learning_dir or str(resolve_learning_dir(_settings()))
    deployments = (
        ((Path(args.runtime_state), [Path(c) for c in args.shadow_config]),)
        if args.runtime_state else ()
    )
    probe = StockcoreProbe(
        Path(args.lake_root), Path(args.features_root), deployments,
        readiness_bin=Path(args.readiness_bin) if args.readiness_bin else None,
        readiness_scratch=Path(args.readiness_scratch) if args.readiness_scratch else None,
    )
    packages = () if args.no_package else tuple(args.package or DEFAULT_PACKAGES)
    report = build_data_completeness(market=args.market, sessions=args.sessions, probe=probe, packages=packages)
    if not args.dry_run:
        root = Path(args.out_dir) if args.out_dir else data_completeness_dir(learning_dir)
        stamp = datetime.now(_KST).strftime("%Y-%m-%d")
        write_json(root / f"{args.market}_{stamp}.json", report)
    print(format_completeness_summary(report))
    # 결손이 있어도 exit 0 이다 — 이 배치는 **측정**이고, 결손은 산출물이지 실행 실패가 아니다.
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
