#!/usr/bin/env python3
"""KP-2a 1회용 수리 — ShadowBook 실현 누적 과소계상 정정(청산 저널에서 재계산).

## 무엇이 틀렸나 (2026-08-03 실측)

``data/ledger/counterfactual/shadow_book.json`` 의 ``equity.realized_net_total_krw`` 는 러너가
청산마다 더해 나가는 **증분 누적기**(``shadow_lifecycle._accrue_realized``)라, 누적기가 도입된
시점보다 앞선 청산을 영원히 잃는다. 실제로 2026-07-02 이전에 청산된 승리 2건(+160,610.96원)이
빠진 채 ``-151,463.69`` 로 굳어 있었고(저널 진실 = ``+9,147.27``), 그 스칼라를 그대로 읽는
KP-2 자본곡선 원장(``data/learning/equity_curve/counterfactual.json``)의 과거 행까지 같은 폭으로
눌려 있다. 저널(append-only TRADE_CLOSED)은 처음부터 온전했다 — **진실은 저널 쪽이다.**

## 이 스크립트가 하는 일

  1. **러너가 살아 있으면 거부한다.** book·곡선 원장의 유일한 writer 가 러너라, 살아 있는 동안
     고치면 다음 영속에서 통째로 덮여 사라진다(조회 실패도 '살아 있음'으로 본다 = fail-closed).
  2. 두 파일을 ``<name>.bak-YYYYMMDD`` 로 **복사**한다(삭제·이동 0. 이미 있으면 덮지 않고 중단).
  3. 정정값을 **하드코딩하지 않고 저널에서 재계산**한다 —
     ``equity_curve.reconcile_realized_totals`` (= 대시보드·레이스 보드와 같은 로더·같은 net 규약,
     CORRECTION 무효화 포함) 이 낸 저널 합계가 그대로 새 ``realized_net_total_krw`` 다.
  4. ``peak_equity_krw`` 는 청산 시각 순서로 ``명목자본 + 실현누적`` 을 훑어 **하한**을 낸다
     (``_accrue_realized`` 의 HWM 식과 동일). 장중 미실현 고점은 저널에 없으므로 기존 peak 보다
     낮아질 수 없게 ``max`` 로만 올린다 — HWM 을 내리는 일은 절대 없다.
  5. 곡선 원장의 각 행에 **같은 상수 오프셋**(= 빠진 금액)을 더하고, 그 결과가 그 날짜까지의
     저널 누적과 일치하는지 행마다 검증한다. 한 행이라도 어긋나면 "상수 오프셋" 전제가 깨진
     것이므로 **적용을 거부**한다(추정으로 덮어쓰지 않는다).
  6. ``--apply`` 가 없으면 dry-run: 무엇을 어떻게 바꿀지 출력만 하고 파일을 만지지 않는다.
     적용 후에는 같은 정합 함수로 재검증해 결과를 출력한다.

## 실행

    .venv/bin/python scripts/ops/repair_shadow_book_realized.py           # dry-run(기본)
    .venv/bin/python scripts/ops/repair_shadow_book_realized.py --apply   # 러너 정지 상태에서만

⚠️ ``peak_equity_krw`` 상향은 누적 손실제한(drawdown) 게이트의 분모를 **실제 도달했던 고점**으로
되돌리는 것이라 게이트가 그만큼 엄격해진다. 낮은 peak 을 유지하는 것은 관대한 게 아니라 틀린 것이다.
"""
from __future__ import annotations

import argparse
import importlib.util
import math
import subprocess
import sys
from collections.abc import Callable
from dataclasses import dataclass, replace
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO) not in sys.path:  # 경로·정합 SSOT 재사용(리터럴 복제 금지) — stock_desk.py 동형
    sys.path.insert(0, str(_REPO))

from trade.infra.runtime.run_mode import RunMode, resolve_partition  # noqa: E402
from trade.learn.measurement.equity_curve import (  # noqa: E402
    DEFAULT_RECONCILE_TOLERANCE_KRW,
    RECONCILE_GAP,
    RECONCILE_MATCH,
    EquityPoint,
    RealizedReconcile,
    clear_journal_total_cache,
    load_equity_curve,
    reconcile_realized_totals,
    write_equity_curve,
)
from trade.learn.measurement.shadow_trade_summary import (  # noqa: E402
    exit_date,
    load_shadow_closed_trades,
    net_pnl,
)
from trade.shared.contracts.trade_journal import TradeStatus  # noqa: E402
from trade.shared.market_session import KST  # noqa: E402
from trade.shared.paths import (  # noqa: E402
    DATA_LEDGER_DIR,
    DATA_STATE_DIR,
    equity_curve_path,
    shadow_book_path,
)
from trade.shared.utils.atomic_json import (  # noqa: E402
    JsonStateRead,
    read_json_state,
    write_json,
)

_MODE = RunMode.COUNTERFACTUAL
_DESK_PROBE = Path(__file__).resolve().parent / "stock_desk.py"
_PROBE_TIMEOUT_S = 5.0

# 행 검증 허용오차 = 정합 센서와 같은 값(원장 4자리 반올림 위·회계 오차 아래).
_ROW_TOLERANCE_KRW = DEFAULT_RECONCILE_TOLERANCE_KRW

_desk_module: Any | None = None


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 러너 생사 (수리 대상의 유일한 writer)
# ══════════════════════════════════════════════════════════════════════════════════════

def _desk() -> Any:
    """``scripts/ops/stock_desk.py`` 로드 — 러너 생사 판정(PID 원장 + ps + pgrep)의 기존 SSOT.

    ``scripts/ops`` 는 패키지가 아니라 파일 경로로 로드한다(테스트가 런처를 여는 방식과 동일).
    """
    global _desk_module
    if _desk_module is None:
        spec = importlib.util.spec_from_file_location("stockbot_runner_probe", _DESK_PROBE)
        if spec is None or spec.loader is None:      # 파일 자체가 없다 = 판정 불가
            raise RuntimeError(f"러너 생사 판정 모듈을 열 수 없다: {_DESK_PROBE}")
        module = importlib.util.module_from_spec(spec)
        sys.modules[spec.name] = module
        spec.loader.exec_module(module)
        _desk_module = module
    return _desk_module


def _pgrep_runner_module(_trade_env: Path) -> bool:
    """러너 모듈 토큰만으로 넓게 훑는다 — 런처의 ``--env-file`` 패턴보다 **의도적으로 넓게**.

    원장을 고치는 작업이라 "다른 env 로 떴을 수도"를 놓치면 안 된다. 조회 자체가 실패하면
    살아 있다고 본다(fail-closed — 모르면 고치지 않는다).
    """
    try:
        out = subprocess.run(
            ["/usr/bin/pgrep", "-f", _desk()._RUNNER_MODULE],
            capture_output=True, text=True, timeout=_PROBE_TIMEOUT_S, check=False,
        )
    except (OSError, subprocess.SubprocessError, RuntimeError):
        return True
    return out.returncode == 0 and out.stdout.strip() != ""


def runner_is_alive() -> bool:
    """트레이드 러너가 떠 있는가 — PID 원장 + ps 신원확인(런처 SSOT) + 넓은 pgrep 2차."""
    try:
        desk = _desk()
    except RuntimeError:
        return True                      # 판정 불가 = 거부(fail-closed)
    return bool(desk.runner_alive(
        desk._RUNNER_PIDFILE, desk._trade_env(), pgrep_lookup=_pgrep_runner_module
    ))


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 수리 계획 (전부 저널에서 재계산 — 상수 하드코딩 0)
# ══════════════════════════════════════════════════════════════════════════════════════

@dataclass(frozen=True)
class CurveRowRepair:
    """자본곡선 원장 한 행의 정정 전/후 + 그 행이 저널과 맞는지."""

    date: str
    realized_before: float
    realized_after: float
    equity_before: float
    equity_after: float
    journal_cumulative_krw: float
    verified: bool


@dataclass(frozen=True)
class RepairPlan:
    """무엇을 어떻게 고칠지 — 적용 전에 통째로 출력되는 계획."""

    book_path: Path
    curve_path: Path
    ledger_dir: Path
    reconcile: RealizedReconcile
    delta_krw: float | None = None            # book 에 더해야 할 금액(= 저널 - book)
    realized_before: float | None = None
    realized_after: float | None = None
    peak_before: float | None = None
    peak_after: float | None = None
    equity_base_krw: float | None = None
    curve_mode: str | None = None
    rows: tuple[CurveRowRepair, ...] = ()
    notes: tuple[str, ...] = ()
    blockers: tuple[str, ...] = ()

    @property
    def repairable(self) -> bool:
        return not self.blockers and self.delta_krw is not None


def _book_equity_block(book_path: Path) -> tuple[dict[str, Any] | None, dict[str, Any] | None, str | None]:
    """book 원본 dict 와 그 ``equity`` 블록. 판독 불가면 사유."""
    raw = read_json_state(book_path)
    if raw is JsonStateRead.MISSING:
        return None, None, f"shadow_book 부재({book_path})."
    if raw is JsonStateRead.UNREADABLE or not isinstance(raw, dict):
        return None, None, f"shadow_book 손상/판독 불가({book_path})."
    equity = raw.get("equity")
    if not isinstance(equity, dict):
        return raw, None, "shadow_book 에 equity 블록이 없다 — 수리 대상 필드를 특정할 수 없다."
    return raw, equity, None


def _finite(value: Any) -> float | None:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    out = float(value)
    return out if math.isfinite(out) else None


def _closed_with_net(ledger_dir: Path) -> list[tuple[str | None, float]]:
    """저널의 (청산일, net) 목록 — 청산 시각 오름차순. 접근자는 shadow_trade_summary SSOT 재사용."""
    trades = load_shadow_closed_trades(ledger_dir)
    out: list[tuple[str | None, float]] = []
    for trade in trades:
        if trade.status is not TradeStatus.CLOSED or trade.outcome is None:
            continue
        value = net_pnl(trade)
        if value is None:
            continue
        out.append((exit_date(trade), value))
    # 청산일 결손(구형 레코드)은 정렬 끝으로 — 누적 자체에는 들어간다(합계는 날짜와 무관).
    out.sort(key=lambda item: (item[0] is None, item[0] or ""))
    return out


def _journal_cumulative_as_of(closed: list[tuple[str | None, float]], date: str) -> float:
    """그 날짜(포함)까지 청산된 net 합계. 청산일 결손 레코드는 어느 날짜에도 귀속하지 않는다."""
    return math.fsum(v for day, v in closed if day is not None and day <= date)


def _peak_lower_bound(closed: list[tuple[str | None, float]], base: float) -> float:
    """청산 순서로 훑은 ``명목 + 실현누적`` 의 최댓값(= HWM 하한).

    ``_accrue_realized`` 가 청산마다 갱신하는 peak 과 같은 식이다. 장중 미실현 고점은 저널에
    없으므로 이것은 **하한**이며, 호출자가 기존 peak 과 ``max`` 로만 합친다(HWM 하향 금지).
    """
    running = 0.0
    peak = base
    for _day, value in closed:
        running += value
        peak = max(peak, base + running)
    return peak


def build_repair_plan(
    book_path: Path,
    curve_path: Path,
    *,
    equity_base_krw: float | None = None,
) -> RepairPlan:
    """저널 재계산 기반 수리 계획. 파일을 만지지 않는다(순수 판독)."""
    ledger_dir = book_path.parent
    clear_journal_total_cache()        # 적용 전후 재판독이 캐시에 걸리지 않게
    reconcile = reconcile_realized_totals(book_path, ledger_dir)
    _raw, equity, error = _book_equity_block(book_path)
    if error is not None or equity is None:
        return RepairPlan(
            book_path=book_path, curve_path=curve_path, ledger_dir=ledger_dir,
            reconcile=reconcile, blockers=(error or "shadow_book equity 블록 부재",),
        )

    realized_before = _finite(equity.get("realized_net_total_krw"))
    peak_before = _finite(equity.get("peak_equity_krw"))
    if reconcile.status != RECONCILE_GAP:
        note = reconcile.note or "book 실현 누적이 청산 저널과 일치한다."
        blockers = () if reconcile.status == RECONCILE_MATCH else (f"정합 판정 불가 — {note}",)
        return RepairPlan(
            book_path=book_path, curve_path=curve_path, ledger_dir=ledger_dir,
            reconcile=reconcile, realized_before=realized_before, peak_before=peak_before,
            notes=(note,), blockers=blockers,
        )

    # 정정값 = 저널 net 합계(정합 함수가 4자리로 낸 값 그대로). 0.0001원 아래는 회계적으로 무의미하고
    # 재검증 허용오차(0.01원) 안이라 적용 후에도 MATCH 로 선다 — 여기서 자릿수를 새로 정하지 않는다.
    assert reconcile.journal_realized_net_krw is not None    # GAP = 두 합계 모두 산출됨
    realized_after = reconcile.journal_realized_net_krw
    delta = realized_after - (realized_before if realized_before is not None else 0.0)

    ledger = load_equity_curve(curve_path)
    notes: list[str] = []
    blockers: list[str] = []
    if ledger.error is not None:
        blockers.append(f"{ledger.error} 곡선 원장을 고칠 수 없다.")
    if ledger.malformed:
        blockers.append(f"곡선 원장에 판독 불가 행 {ledger.malformed}건 — 통째로 다시 쓰면 유실된다.")

    base = equity_base_krw
    if base is None and ledger.rows:
        base = ledger.rows[-1].equity_base_krw       # 곡선이 이미 영속한 명목자본(사이징 SSOT 산출)
        notes.append(f"명목자본은 곡선 마지막 행에서 읽었다: {base:,.4f}원")
    if base is None:
        notes.append("명목자본 미확보 — peak 재계산을 건너뛴다(--equity-base-krw 로 주입 가능).")

    try:
        closed = _closed_with_net(ledger_dir)
    except (OSError, ValueError) as exc:
        closed = []
        blockers.append(f"청산 저널 재판독 실패({type(exc).__name__}) — 행 검증·peak 산출 불가.")

    peak_after = peak_before
    if base is not None and closed:
        candidate = round(_peak_lower_bound(closed, base), 4)
        peak_after = candidate if peak_before is None else max(peak_before, candidate)

    rows: list[CurveRowRepair] = []
    for row in ledger.rows:
        realized_row_after = row.realized_net_total_krw + delta
        cumulative = _journal_cumulative_as_of(closed, row.date)
        verified = abs(realized_row_after - cumulative) <= _ROW_TOLERANCE_KRW
        rows.append(CurveRowRepair(
            date=row.date,
            realized_before=row.realized_net_total_krw,
            realized_after=round(realized_row_after, 4),
            equity_before=row.equity_krw,
            equity_after=round(row.equity_krw + delta, 4),
            journal_cumulative_krw=round(cumulative, 4),
            verified=verified,
        ))
    unverified = [r.date for r in rows if not r.verified]
    if unverified:
        blockers.append(
            "상수 오프셋 전제가 깨진 행이 있다(그 날짜까지의 저널 누적과 불일치): "
            f"{', '.join(unverified)} — 추정으로 덮어쓰지 않는다."
        )

    curve_mode = None
    raw_curve = read_json_state(curve_path)
    if isinstance(raw_curve, dict) and isinstance(raw_curve.get("mode"), str):
        curve_mode = raw_curve["mode"]
    elif ledger.rows:
        curve_mode = ledger.rows[0].mode
    if rows and not curve_mode:
        blockers.append("곡선 원장의 mode 를 확정할 수 없다 — 파티션 라벨을 지어내지 않는다.")

    return RepairPlan(
        book_path=book_path, curve_path=curve_path, ledger_dir=ledger_dir,
        reconcile=reconcile,
        delta_krw=round(delta, 6),
        realized_before=realized_before,
        realized_after=realized_after,
        peak_before=peak_before,
        peak_after=peak_after,
        equity_base_krw=base,
        curve_mode=curve_mode,
        rows=tuple(rows),
        notes=tuple(notes),
        blockers=tuple(blockers),
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 적용 (백업 → atomic write → 재검증)
# ══════════════════════════════════════════════════════════════════════════════════════

def backup_path(path: Path, now: datetime) -> Path:
    return path.with_name(f"{path.name}.bak-{now.astimezone(KST):%Y%m%d}")


def make_backup(path: Path, now: datetime) -> Path:
    """``<name>.bak-YYYYMMDD`` 사본 생성. 원본 무접촉이고, 같은 이름이 이미 있으면 덮지 않고 중단."""
    target = backup_path(path, now)
    payload = path.read_bytes()          # 먼저 읽는다 — 읽기 실패 시 빈 백업 파일을 남기지 않게
    with open(target, "xb") as out:      # 배타 생성 — 기존 백업을 절대 덮지 않는다
        out.write(payload)
    return target


def _rescaled_weights(
    weights: tuple, equity_after: float
) -> tuple[tuple[str, float, float], ...]:
    """정정된 equity 로 종목별 비중만 재계산(가치는 관측값이라 손대지 않는다).

    equity 가 0 이하로 정정되면 비중 자체가 정의되지 않으므로 빈 구성으로 돌려준다(0 으로 채우지
    않는다 — producer 의 규약과 같다).
    """
    if not weights:
        return ()
    if not math.isfinite(equity_after) or equity_after <= 0.0:
        return ()
    return tuple(
        (symbol, value, round(value / equity_after, 8)) for symbol, value, _old in weights
    )


def apply_repair(plan: RepairPlan, *, now: datetime) -> tuple[list[Path], RealizedReconcile]:
    """계획 적용: 백업 → book 정정 → 곡선 행 정정 → 정합 재검증. 반환 = (백업 경로들, 재검증)."""
    if not plan.repairable:
        raise RuntimeError("수리 불가 계획으로 apply 를 호출했다(blockers 확인).")

    backups = [make_backup(plan.book_path, now)]
    if plan.rows:
        backups.append(make_backup(plan.curve_path, now))

    raw, equity, error = _book_equity_block(plan.book_path)
    if error is not None or raw is None or equity is None:
        raise RuntimeError(f"백업 후 book 재판독 실패: {error}")
    # 계획 수립 이후 book 이 바뀌었다 = 누군가 쓰고 있다(러너 판정을 빠져나간 writer). 덮지 않는다.
    if _finite(equity.get("realized_net_total_krw")) != plan.realized_before:
        raise RuntimeError(
            "계획 수립 이후 shadow_book 이 변경됐다 — 다른 writer 가 살아 있다. 적용을 중단한다."
        )
    equity["realized_net_total_krw"] = plan.realized_after
    if plan.peak_after is not None:
        equity["peak_equity_krw"] = plan.peak_after
    raw["equity"] = equity
    write_json(plan.book_path, raw)

    if plan.rows and plan.curve_mode:
        stamp = now.astimezone(KST).strftime("%Y-%m-%d %H:%M KST")
        by_date = {r.date: r for r in plan.rows}
        ledger = load_equity_curve(plan.curve_path)
        # write_equity_curve 는 **로드된 행만** 다시 쓴다 = 판독 불가 행은 그 순간 영구 삭제된다.
        # book 은 이미 정정했으므로(백업 존재) 여기서 멈추고 사람이 손상 행을 먼저 수리하게 한다.
        if ledger.malformed:
            raise RuntimeError(
                f"자본곡선 원장에 판독 불가 행 {ledger.malformed}개 — 재작성하면 그 행이 영구 "
                f"삭제된다. 곡선 정정을 중단한다(book 은 정정됨·백업 {backups}). 손상 행 수리 후 재실행."
            )
        repaired: list[EquityPoint] = []
        for row in ledger.rows:
            fix = by_date.get(row.date)
            if fix is None:
                repaired.append(row)
                continue
            repaired.append(replace(
                row,
                realized_net_total_krw=fix.realized_after,
                equity_krw=fix.equity_after,
                # equity 가 바뀌면 종목별 비중의 분모가 바뀐다 — 가치(분자)는 그대로 두고 비중만
                # 재계산해 weight = value / equity 항등식을 복원한다(안 하면 정정된 행의 비중이
                # 옛 equity 기준으로 남아 조용히 틀린다). 빈 구성(구 행)은 그대로 빈 채로 둔다.
                position_weights=_rescaled_weights(row.position_weights, fix.equity_after),
                realized_reconcile_status=RECONCILE_MATCH,
                realized_reconcile_gap_krw=round(
                    fix.realized_after - fix.journal_cumulative_krw, 4
                ),
                reconcile_note=(
                    f"KP-2a 수리 {stamp}: 실현 누적 {plan.delta_krw:+,.4f}원 정정"
                    "(청산 저널 재계산 — 누적기 도입 이전 청산 누락분)"
                ),
            ))
        write_equity_curve(plan.curve_path, tuple(repaired), mode=plan.curve_mode)

    clear_journal_total_cache()
    return backups, reconcile_realized_totals(plan.book_path, plan.ledger_dir)


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. CLI
# ══════════════════════════════════════════════════════════════════════════════════════

def _fmt(value: float | None) -> str:
    return "미확인" if value is None else f"{value:,.4f}"


def print_plan(plan: RepairPlan, *, apply: bool) -> None:
    print(f"book   : {plan.book_path}")
    print(f"곡선   : {plan.curve_path}")
    print(f"저널   : {plan.ledger_dir}")
    r = plan.reconcile
    print(
        f"정합   : {r.status} · book {_fmt(r.book_realized_net_krw)} vs "
        f"저널 {_fmt(r.journal_realized_net_krw)} (청산 {r.closed_count}건, gap {_fmt(r.gap_krw)})"
    )
    for note in plan.notes:
        print(f"참고   : {note}")
    if plan.delta_krw is not None:
        print("")
        print(f"[shadow_book] realized_net_total_krw : {_fmt(plan.realized_before)}"
              f"  →  {_fmt(plan.realized_after)}   ({plan.delta_krw:+,.4f})")
        print(f"[shadow_book] peak_equity_krw        : {_fmt(plan.peak_before)}"
              f"  →  {_fmt(plan.peak_after)}"
              + ("   (변화 없음)" if plan.peak_before == plan.peak_after else "   (HWM 하한 상향)"))
        if plan.rows:
            print("")
            print(f"[equity_curve] {len(plan.rows)}행 (mode={plan.curve_mode})")
            for row in plan.rows:
                flag = "OK" if row.verified else "불일치"
                print(
                    f"  {row.date}  realized {_fmt(row.realized_before)} → {_fmt(row.realized_after)}"
                    f" · equity {_fmt(row.equity_before)} → {_fmt(row.equity_after)}"
                    f"  [저널 누적 {_fmt(row.journal_cumulative_krw)} · {flag}]"
                )
    for blocker in plan.blockers:
        print(f"차단   : {blocker}")
    if not apply and plan.repairable:
        print("")
        print("dry-run — 파일을 만지지 않았다. 적용하려면 러너를 세운 뒤 --apply 를 붙인다.")


def main(
    argv: list[str] | None = None,
    *,
    runner_alive_fn: Callable[[], bool] | None = None,
    now: datetime | None = None,
) -> int:
    parser = argparse.ArgumentParser(
        description="ShadowBook 실현 누적 과소계상 수리(청산 저널 재계산·1회용)",
    )
    parser.add_argument("--apply", action="store_true", help="실제로 적용(없으면 dry-run)")
    parser.add_argument("--book", default=None, help="shadow_book.json 경로(기본 = counterfactual 파티션)")
    parser.add_argument("--curve", default=None, help="자본곡선 원장 경로(기본 = data/learning)")
    parser.add_argument("--equity-base-krw", type=float, default=None,
                        help="명목자본(peak 재계산용). 미지정 시 곡선 원장 마지막 행에서 읽는다")
    args = parser.parse_args(argv)

    at = now or datetime.now(UTC)
    partition = resolve_partition(_MODE, state_root=DATA_STATE_DIR, log_root=DATA_LEDGER_DIR)
    book_path = Path(args.book) if args.book else shadow_book_path(partition.log_dir)
    curve_path = Path(args.curve) if args.curve else equity_curve_path(mode=_MODE.value)

    alive = (runner_alive_fn or runner_is_alive)()
    if alive:
        print("거부: 트레이드 러너가 살아 있다(또는 생사를 확인할 수 없다).")
        print("      book·곡선 원장의 writer 는 러너다 — 지금 고치면 다음 영속에서 덮인다.")
        print("      러너를 정지한 뒤 다시 실행한다(이 스크립트는 프로세스를 건드리지 않는다).")
        return 1

    plan = build_repair_plan(book_path, curve_path, equity_base_krw=args.equity_base_krw)
    print_plan(plan, apply=args.apply)
    if plan.blockers:
        return 1
    if plan.delta_krw is None:
        print("")
        print("수리 대상 없음 — book 실현 누적이 청산 저널과 이미 일치한다.")
        return 0
    if not args.apply:
        return 0

    try:
        backups, verified = apply_repair(plan, now=at)
    except FileExistsError as exc:
        print(f"중단: 같은 날짜의 백업이 이미 있다({exc.filename}) — 기존 백업을 덮지 않는다.")
        return 1
    except (RuntimeError, OSError) as exc:
        print(f"중단: {exc}")
        return 1
    print("")
    for path in backups:
        print(f"백업   : {path}")
    print(f"재검증 : {verified.status} · gap {_fmt(verified.gap_krw)}")
    if verified.status != RECONCILE_MATCH:
        print("경고   : 적용 후에도 정합이 서지 않는다 — 백업으로 되돌리고 원인을 먼저 찾는다.")
        return 1
    print("완료   : book·곡선 원장이 청산 저널과 일치한다.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
