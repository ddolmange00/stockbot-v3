#!/usr/bin/env python3
"""flow/10 D4-S3 — 날짜파티션 retention 배치 (launchd 래퍼·봇-off·dry-run 기본).

닫힌 ``trade_events-<date>.jsonl`` 파티션을 90일 後 gzip 압축한다(가역·아카이브). **trade_events 삭제 금지**
(정책 delete_after_days=None·감사필수). 활성 파티션(오늘 date / 최근 mtime)은 절대 미접촉. 순수 plan 은
``engine.exit_attribution.retention``(결정론·단위테스트), 이 래퍼는 os.stat + gzip/unlink I/O + launchd.

세 클래스를 한 배치가 돈다: ①날짜파티션 원장(압축/삭제) ②런타임 로그(age 컷 삭제)
③``chart_series/by_id`` 불변 revision(**미참조 ∧ 임계 초과**만 삭제 — 아래 스윕 절 주석).

**안전**: ``--apply`` 없으면 dry-run(무엇을 할지 출력만·파일 무접촉). 압축은 멱등(.gz 존재 시 skip)·.done
마커(``<log_root>/.retention/<date>.done``)로 같은 날 재실행 no-op(--force 우회). READ 외 네트워크/KIS/주문 무접촉.

수동:
  .venv/bin/python scripts/run_retention.py                    # dry-run 전 모드
  .venv/bin/python scripts/run_retention.py --apply            # 실제 압축
  .venv/bin/python scripts/run_retention.py --mode counterfactual --today 2026-09-30 --apply
"""
from __future__ import annotations

import argparse
import gzip
import json
import re
import shutil
import sys
from datetime import date, datetime, timedelta
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.app.runtime.run_mode import (  # noqa: E402
    RunMode,
    RunModeError,
    parse_mode,
    resolve_partition,
)
from stockbot.learning.exit_attribution.retention import (  # noqa: E402
    DEFAULT_POLICIES,
    FIRST5M_VOLUME_POLICY,
    REJECT_POLICY,
    RetentionOp,
    RetentionPolicy,
    parse_partition_file,
    plan_partition_dir,
)
from stockbot.learning.measurement.reject_rollup import (  # noqa: E402
    REJECT_PARQUET_NAME,
    pyarrow_available,
    rollup_reject_to_parquet,
)
from stockbot.markets.kr.calendar.market_session import (  # noqa: E402
    KST as _KST,
)
from stockbot.shared.paths import (  # noqa: E402
    DATA_LEARNING_DIR,
    DATA_LEDGER_DIR,
    DATA_OBSERVE_DIR,
    DATA_STATE_DIR,
    candidates_dir,
    chart_series_dir,
    chart_series_revision_dir,
    chart_series_revision_path,
    first5m_volume_dir,
    measurement_reject_records_dir,
    surface_snapshot_path,
)


def _mtime_date(path: Path) -> date:
    return datetime.fromtimestamp(path.stat().st_mtime, tz=_KST).date()


# ── 런타임 로그 프루닝 (logs/ — 디스크풀→러너크래시 재발 방지) ────────────────────────
# restart_bot.sh 는 기동 시 10MB 초과분만 .prev 로 1회 로테이션한다. 실행 중 누적·구조 변경으로
# 버려진 로그(.out/.err/구 .log/.prev)는 아무도 안 치워 디스크를 채운다 — 2026-07-16 실사고:
# logs/ 280M 잔류(구 launchd_*.out·재설계前 trader_observe.log) → No space left → 러너 04:52 크래시
# → 08:30 장전스캔 미가동. 이 프루너가 keep_days 초과 로그 파일을 매일(launchd retention) 삭제한다.
#
# ⚠️ 2026-07-17 실사고(2회): 실행 중 러너가 열어둔 ``trade_runner.log`` 를 이 스윕이 삭제 → 프로세스는
# 고아 inode 에 계속 write(lsof 실증) → 장애 진단 관측 완전 유실. 근본원인 = mtime-only age 컷의 안전
# 가정("활성 로그는 mtime 최신이라 자동 보존")이 틀린 실패모드가 존재한다: ①러너가 crash/hang(당일 KIS
# 장애) 하면 held-open 로그의 mtime 이 **동결** → 컷오프 아래로 내려감 ②``--today`` 를 미래로 주거나
# ``--runtime-logs-keep-days`` 를 공격적으로 주면(디스크 firefighting) 활성 로그가 컷을 넘음. 열려 있는
# 파일을 unlink 하면 POSIX 상 inode 가 고아가 돼 관측이 조용히 소실된다. mtime 은 "비활성"의 신뢰 가능한
# 프록시가 아니므로, 현행 무날짜 활성 데몬 로그는 mtime/keep-days 와 **무관하게 구조적으로 제외**한다.
#
# 제외 집합 = restart_bot.sh 데몬(``ALL_NAMES="discord_bot trade_runner"`` → ``$name.log``) 이 계속 열어
# 두는 이름-고정 현행 로그뿐. ⚠️ "무날짜 파일 전부 제외" 는 오답 — 07-16 사고의 stale ``trader_observe.log``
# (재설계前 무날짜) 도 무날짜라 그러면 디스크풀 방어가 무력화된다. 정확히 현행 데몬 로그만 화이트리스트한다
# (defunct/rotated/.out/.err/.prev 는 mtime 컷으로 계속 프루닝). 하위 dir·.gitkeep 미접촉.
_ACTIVE_RUNTIME_LOGS = frozenset({"trade_runner.log", "discord_bot.log"})


def _prune_runtime_logs(
    logs_dir: Path, *, today: date, keep_days: int, apply: bool
) -> tuple[int, int]:
    """logs_dir 최상위의 keep_days 초과 파일 삭제. 반환=(삭제수, 해제바이트). dry-run 은 출력만.

    현행 데몬 활성 로그(``_ACTIVE_RUNTIME_LOGS``)는 mtime/keep-days 무관 구조적 제외 — 열린 파일
    unlink → 고아 inode → 관측 소실 재발 방지(2026-07-17 사고).
    """
    if not logs_dir.is_dir():
        return (0, 0)
    cutoff = today - timedelta(days=keep_days)
    label = "APPLY" if apply else "DRY-RUN"
    deleted = freed = 0
    for path in sorted(logs_dir.iterdir()):
        if not path.is_file() or path.name == ".gitkeep":
            continue  # 하위 dir(.retention 마커 등)·gitkeep 보존
        if path.name in _ACTIVE_RUNTIME_LOGS:
            continue  # 현행 데몬 활성 로그 — mtime/keep-days 무관 구조적 보존(열린 파일 unlink 방지)
        try:
            mdate = _mtime_date(path)
            size = path.stat().st_size
        except OSError:
            continue
        if mdate > cutoff:
            continue  # 활성/최근 로그 보존
        print(f"[{label}] DELETE-LOG {path}  (mtime {mdate} <= {cutoff}, keep_days={keep_days})")
        if apply:
            try:
                path.unlink()
            except OSError as exc:
                print(f"  prune skip {path}: {exc}")
                continue
        deleted += 1
        freed += size
    return (deleted, freed)


# ── chart_series 불변 revision 스윕 (data/observe/chart_series/by_id/) ─────────────────────
# ChartSeries 는 두 벌로 영속된다: latest 포인터(``<MKT>_<sym>_<interval>.json`` — 종목×시간축당 1개라
# 상한 있음)와 **불변 revision 사본**(``by_id/bars_<24hex>.json``). 봉이 하나만 늘어도 새 id 가 생기므로
# by_id 는 상한이 없다 — 2026-08-17 실측 7,137파일 445MB(약 9일치 = 55MB/일 증가). 어떤 retention 도 이
# 디렉토리를 보지 않았다(produce_kr_company_analysis 의 분봉 심도 예산 주석이 "retention 대상이 아니다"라고
# 자가 각인할 정도로 알려진 구멍).
#
# 삭제는 **확정 미참조 ∧ 임계 초과** 를 동시에 만족할 때만 한다. 네 가드가 서로 다른 실패를 막는다:
# ① 참조 수집은 **필드명이 아니라 값의 모양**(``bars_`` + 24 hex)으로 한다. 실측 pin 필드는 회사분석
#    한 문서 안에서만도 9종이다(market_snapshot.bar_revision · .intraday_bar_revision ·
#    .intraday_bar_revisions.<interval> · valuation.price_revision · technicals.bar_revision ·
#    derived_metrics.bar_revision · evidence.sections[].member_revisions[] — 후보·큐 쪽은
#    candidate_evidence.bar_revision · scenario_match_set.outcomes[].evidence_keys[]). 필드를 열거하면
#    스키마가 늘 때마다 조용히 누락돼 **오삭제**가 된다. 값-모양 수집은 언제나 과보존 방향으로만 틀린다.
# ② 판독 불가(OSError·JSON 파싱 실패) 참조 문서가 하나라도 있으면 **스윕 전체를 중단**한다. 손상 문서에서
#    regex 로 건진 id 는 온전한 앞부분일 뿐이라, 못 본 pin 을 미참조로 오판하면 정본이 사라진다 —
#    삭제는 확정 미참조에만 허용한다(stale/unknown 을 정상으로 강등하지 않는다는 규율의 삭제판).
# ③ revision 이 있는데 latest 포인터가 0개면 스캔 범위 자체가 의심스럽다(잘못된 루트·오타) → 중단.
#    두 디렉토리는 형제라 정상 저장소에서 함께 존재한다.
# ④ mtime 이 임계(기본 14일) 이내면 참조 여부와 무관하게 보존한다. **스캔→삭제 사이 레이스 방어**가
#    여기 걸린다: ``ChartSeriesStore.save`` 는 revision 을 먼저 쓰고 latest/pin 을 나중에 쓰므로, 아직
#    아무 문서도 그 id 를 가리키지 않는 창이 실재한다. 갓 쓴 파일은 mtime 이 now 라 후보에서 구조적으로
#    빠진다(창은 초 단위·임계는 일 단위 = 압도적 여유). 같은 이유로 스윕 도중 새로 생긴 파일도 안전하다.
_BAR_SET_ID_RE = re.compile(r"bars_[0-9a-fA-F]{24}")


def _chart_reference_roots(data_root: Path) -> tuple[Path, ...]:
    """revision pin 이 실제로 사는 durable 문서 루트(실측 기반·경로 SSOT 헬퍼로만 조립).

    observe 는 하위 전량이 아니라 pin 을 담는 자리만 든다 — 같은 계층에 SEC 벌크(수 GB)와 스윕 대상인
    by_id 자신이 있어 전량 스캔은 비용·자기참조 둘 다 틀린다. state/ledger/learning 은 통째로 본다
    (시나리오 큐·워치리스트·브리핑·조언·패킷·job·모드 파티션 포지션 원장이 전부 pin 을 든다).

    ``data/us`` 는 제외한다: US EOD 스캔의 bar_revision 은 ``us-eod-yf-<hex>`` 라는 **다른 식별자
    네임스페이스**여서 by_id 파일을 가리키지 않는다(us_trade/observe/us_scan.py::_bar_revision).
    **종목분석**(KR·US)의 pin 은 파일이 아니라 분석 lake(``data/lake/analysis/analysis_deep``)의 문서에 산다 —
    :func:`_analysis_lake_references` 가 저장된 모든 revision 을 버킷 하나씩 따로 읽는다.
    """
    observe_root = data_root / Path(DATA_OBSERVE_DIR).name
    return (
        chart_series_dir(observe_root),             # latest 포인터가 든 자기 bar_set_id
        candidates_dir(observe_root),               # 후보 evidence·시나리오 매치 evidence_keys
        surface_snapshot_path(observe_root),        # 데스크 read-model(지금 화면이 여는 revision)
        data_root / Path(DATA_STATE_DIR).name,      # 큐·워치리스트·브리핑·조언·패킷·job·포지션 원장
        data_root / Path(DATA_LEDGER_DIR).name,     # 체결·포지션 원장
        data_root / Path(DATA_LEARNING_DIR).name,   # thesis·측정·forward 저널
    )


def _analysis_lake_references(data_root: Path) -> tuple[set[str], list[Path], int]:
    """분석 lake 에 저장된 종목분석 문서 전부(현재 분석만이 아니라 모든 revision — 옛 revision 도 id 로 다시
    읽히므로 그 pin 도 참조다)의 bar_set_id. 버킷 하나씩 읽고 그 자리에서 id 만 남긴다(두 시장 전 판본을 한
    번에 들면 US 만 1.2 GB — 메모리 인벤토리 §2 #1·#2). 반환=(참조 id 소문자 집합, 읽지 못한 시장 파티션,
    읽은 문서 수). 바인딩이 없거나 lake 를 읽지 못하면 그 시장을 판독불가로 돌려 스윕을 멈추게 한다(모름이면
    보존 — 앞 버킷에서 이미 모은 id 도 그대로 보존 쪽)."""
    from stockbot.shared.analysis_lake import ANALYSIS_MARKETS, deep_buckets, deep_texts
    from stockbot.shared.paths import analysis_lake_dir

    observe_root = data_root / Path(DATA_OBSERVE_DIR).name
    lake = analysis_lake_dir(observe_root)
    referenced: set[str] = set()
    unreadable: list[Path] = []
    scanned = 0
    for market in ANALYSIS_MARKETS:
        try:
            for bucket in range(deep_buckets()):
                for _symbol, text in deep_texts(lake, market, all_revisions=True, bucket=bucket):
                    scanned += 1
                    referenced.update(match.group(0).lower() for match in _BAR_SET_ID_RE.finditer(text))
        except (RuntimeError, ValueError):
            unreadable.append(lake / "analysis_deep" / f"market={market}")
    return referenced, unreadable, scanned


def _collect_chart_revision_refs(
    data_root: Path, *, revision_dir: Path
) -> tuple[set[str], list[Path], int]:
    """참조 중인 bar_set_id 수집. 반환=(참조 id 소문자 집합, 판독불가 문서, 스캔한 문서 수).

    id 는 소문자로 정규화해 담는다(파일 stem 도 소문자 비교) — 대소문자가 다른 표기로 pin 돼 있어도
    보존 쪽으로 걸리게 하는 과보존 정규화다. 판독불가 문서는 호출자가 스윕 중단 사유로 쓴다(가드 ②).
    """
    referenced: set[str] = set()
    unreadable: list[Path] = []
    scanned = 0
    for root in _chart_reference_roots(data_root):
        if root.is_file():
            files: list[Path] = [root]
        elif root.is_dir():
            # by_id 자신은 참조원이 아니라 스윕 대상 — 구조적 제외(자기참조로 전량 보존되면 무의미).
            files = sorted(p for p in root.rglob("*.json") if revision_dir not in p.parents)
        else:
            continue  # 부재 루트 = 이 저장소에 그 계층이 없음(참조 0 — 가드 ③④가 계속 방어)
        for path in files:
            try:
                text = path.read_text(encoding="utf-8")
            except (OSError, UnicodeDecodeError):
                unreadable.append(path)
                continue
            scanned += 1
            try:
                json.loads(text)
            except ValueError:
                unreadable.append(path)  # 손상 = pin 전량을 봤다는 보장 없음 → 모름(보존)
                continue
            referenced.update(match.group(0).lower() for match in _BAR_SET_ID_RE.finditer(text))
    lake_referenced, lake_unreadable, lake_scanned = _analysis_lake_references(data_root)
    referenced.update(lake_referenced)
    unreadable.extend(lake_unreadable)
    scanned += lake_scanned
    return referenced, unreadable, scanned


def _sweep_chart_revisions(
    data_root: Path, *, today: date, keep_days: int, apply: bool, max_lines: int = 20
) -> tuple[int, int]:
    """미참조 ∧ 임계 초과 revision 삭제. 반환=(삭제수, 해제바이트). dry-run 은 출력만·파일 무접촉."""
    observe_root = data_root / Path(DATA_OBSERVE_DIR).name
    revision_dir = chart_series_revision_dir(observe_root)
    latest_dir = chart_series_dir(observe_root)
    label = "APPLY" if apply else "DRY-RUN"
    if not revision_dir.is_dir():
        print(f"chart-revision sweep {label}: no revision dir ({revision_dir}) — skip")
        return (0, 0)
    revisions = sorted(revision_dir.glob("bars_*.json"))  # 원자쓰기 tmp(tmp*.tmp)는 구조적 제외
    if not revisions:
        print(f"chart-revision sweep {label}: 0 revisions in {revision_dir} — skip")
        return (0, 0)
    latest_pointers = len(list(latest_dir.glob("*.json"))) if latest_dir.is_dir() else 0
    if latest_pointers == 0:  # 가드 ③
        print(
            f"chart-revision sweep {label} BLOCKED: revisions={len(revisions)} 인데 latest 포인터 0개"
            f"({latest_dir}) — 참조 스캔 범위가 의심되어 삭제 0(모름이면 보존)"
        )
        return (0, 0)
    referenced, unreadable, ref_files = _collect_chart_revision_refs(
        data_root, revision_dir=revision_dir
    )
    if unreadable:  # 가드 ②
        for path in unreadable[:max_lines]:
            print(f"  unreadable reference doc: {path}")
        if len(unreadable) > max_lines:
            print(f"  ... {len(unreadable) - max_lines} more unreadable reference docs")
        print(
            f"chart-revision sweep {label} BLOCKED: 판독불가 참조 문서 {len(unreadable)}건 — pin 전량을"
            " 확인할 수 없어 삭제 0(모름이면 보존). 손상 문서를 고치거나 치운 뒤 재실행."
        )
        return (0, 0)
    cutoff = today - timedelta(days=keep_days)
    kept_referenced = kept_recent = deleted = freed = printed = 0
    for path in revisions:
        try:
            chart_series_revision_path(observe_root, path.stem)
        except ValueError:
            continue  # 규약 밖 이름 = 우리가 만든 revision 아님(미접촉)
        try:
            mdate = _mtime_date(path)
            size = path.stat().st_size
        except OSError:
            continue  # stat 불가 = 상태 모름(미접촉)
        if path.stem.lower() in referenced:
            kept_referenced += 1
            continue
        if mdate > cutoff:  # 가드 ④ — 임계 이내는 참조 무관 보존
            kept_recent += 1
            continue
        if printed < max_lines:
            print(
                f"[{label}] DELETE-BARS {path}  "
                f"(unreferenced, mtime {mdate} <= {cutoff}, keep_days={keep_days})"
            )
            printed += 1
        elif printed == max_lines:
            print(f"[{label}] DELETE-BARS ... (이하 줄 생략 — 총계는 아래 요약의 deleted)")
            printed += 1
        if apply:
            try:
                path.unlink()
            except OSError as exc:
                print(f"  sweep skip {path}: {exc}")
                continue
        deleted += 1
        freed += size
    print(
        f"chart-revision sweep {label}: revisions={len(revisions)} "
        f"keep_referenced={kept_referenced} keep_recent={kept_recent} deleted={deleted} "
        f"freed_mb={freed / 1_048_576:.1f} refs={len(referenced)} ref_docs={ref_files} "
        f"keep_days={keep_days}"
    )
    return (deleted, freed)


def _collect(partition_dir: Path, policy: RetentionPolicy) -> list:
    """파티션 디렉토리에서 ``<stem><sep><date>.jsonl[.gz]`` 만 PartitionFile 로(legacy/무관 파일 미접촉)."""
    out = []
    if not partition_dir.is_dir():
        return out
    for p in sorted(partition_dir.iterdir()):
        if not p.is_file():
            continue
        pf = parse_partition_file(p, policy.stem, _mtime_date(p), separator=policy.separator)
        if pf is not None:
            out.append(pf)
    return out


def _compress(path: Path) -> Path:
    """gzip 압축(가역) — <name>.gz.tmp 로 쓰고 rename 後 원본 unlink(부분상태 회피). 반환=.gz 경로."""
    gz = path.with_suffix(path.suffix + ".gz")
    tmp = gz.with_name(gz.name + ".tmp")
    with path.open("rb") as src, gzip.open(tmp, "wb") as dst:
        shutil.copyfileobj(src, dst)
    tmp.replace(gz)
    path.unlink()
    return gz


def _make_output_encoding_safe() -> None:
    """콘솔 인코딩이 못 쓰는 글자 하나 때문에 정리 배치가 죽지 않게 한다(전 print 공통).

    실사고(2026-08-17 실행): Windows cp949 콘솔에서 em-dash(U+2014) 를 print 하다
    ``UnicodeEncodeError`` 로 스윕이 **루프 중간에** 중단됐다. 이 파일의 안내문은 전부터 한국어라
    ``retention already done ... — skip`` 같은 기존 줄도 같은 크래시를 안고 있었다(잠복 클래스).
    글자별로 골라 고치면 다음 문구에서 또 터지므로, 출력 스트림 자체를 관대하게 만든다:
    인코딩 불가 글자는 ``?`` 로 강등하고 진행(파일 처리·판정에는 무영향).
    """
    for stream in (sys.stdout, sys.stderr):
        reconfigure = getattr(stream, "reconfigure", None)
        if reconfigure is None:
            continue  # 캡처 스트림 등 reconfigure 미지원 — 그대로 둔다
        try:
            reconfigure(errors="replace")
        except (OSError, ValueError):
            continue


def main(argv: list[str] | None = None) -> int:
    _make_output_encoding_safe()
    p = argparse.ArgumentParser(description="flow/10 D4-S3 날짜파티션 retention 배치")
    p.add_argument("--mode", default="all", help="RunMode 파티션 또는 'all'(전 모드). 기본 all")
    p.add_argument("--today", default=None, help="기준일 YYYY-MM-DD(미지정=오늘 KST·결정론 테스트용)")
    p.add_argument("--state-root", default=str(_REPO / DATA_STATE_DIR))
    p.add_argument("--log-root", default=str(_REPO / DATA_LEDGER_DIR))
    p.add_argument("--apply", action="store_true", help="실제 압축/삭제 수행(미지정=dry-run)")
    p.add_argument("--force", action="store_true", help=".done 마커 무시하고 재실행")
    p.add_argument(
        "--reject-dir", default=str(_REPO / measurement_reject_records_dir()),
        help="reject_records 디렉토리(KR_<date>.jsonl·측정·모드 무관). 압축 90d/삭제 180d",
    )
    p.add_argument(
        "--first5m-dir", default=str(_REPO / first5m_volume_dir()),
        help="first5m_volume 원장 디렉토리(first5m_volume-<date>.jsonl·측정·모드 무관). 압축 90d/삭제 없음",
    )
    p.add_argument(
        "--parquet-rollup", action="store_true",
        help="reject jsonl→parquet 누적 롤업(pyarrow 필요·미설치 시 graceful skip). 압축/삭제 前 실행",
    )
    p.add_argument(
        "--runtime-logs-dir", default=str(_REPO / "logs"),
        help="런타임 로그 디렉토리(logs/). keep-days 초과 최상위 로그파일 삭제(.gitkeep·하위dir 보존)",
    )
    p.add_argument(
        "--runtime-logs-keep-days", type=int, default=14,
        help="런타임 로그 보존일(기본 14). 초과분 삭제 — 활성 로그는 mtime 최신이라 자동 보존",
    )
    p.add_argument(
        "--data-root", default=None,
        help="chart_series revision 스윕이 참조를 수집할 data 루트(기본 = --state-root 의 상위). "
             "state/observe/ledger/learning 형제 계층을 함께 읽는다 — tmp state-root 로 도는 "
             "테스트가 실 데이터를 건드릴 수 없게 하는 구조적 격리",
    )
    p.add_argument(
        "--chart-revision-keep-days", type=int, default=14,
        help="chart_series by_id revision 보존일(기본 14). 이 안쪽은 참조 여부와 무관하게 보존"
             "(스캔→삭제 레이스 방어). 삭제는 미참조 ∧ 임계 초과 동시 충족만",
    )
    args = p.parse_args(argv)

    if args.chart_revision_keep_days < 0:
        # 음수 임계 = cutoff 가 미래 = 전량이 "오래됨" → 레이스 방어가 통째로 사라진다(fail-closed).
        print(f"invalid --chart-revision-keep-days {args.chart_revision_keep_days} (expected >= 0)")
        return 2

    try:
        today = date.fromisoformat(args.today) if args.today else datetime.now(_KST).date()
    except ValueError:
        print(f"invalid --today {args.today!r} (expected YYYY-MM-DD)")
        return 2

    if args.mode == "all":
        modes = list(RunMode)
    else:
        try:
            modes = [parse_mode(args.mode)]
        except RunModeError as exc:
            print(f"invalid --mode {args.mode!r}: {exc}")
            return 2

    log_root = Path(args.log_root)
    marker_dir = log_root / ".retention"
    marker = marker_dir / f"{today.isoformat()}.done"
    if marker.exists() and not args.force:
        print(f"retention already done for {today.isoformat()} ({marker}) — skip (--force to rerun)")
        return 0

    reject_dir = Path(args.reject_dir)
    first5m_dir = Path(args.first5m_dir)

    # reject parquet 롤업(옵트인·pyarrow 선택 의존·압축/삭제 前 = raw 보존 後 cutoff). graceful skip.
    if args.parquet_rollup:
        raw_rejects = [pf.path for pf in _collect(reject_dir, REJECT_POLICY) if not pf.compressed]
        if not pyarrow_available():
            print("parquet rollup skipped: pyarrow 미설치 (gzip retention 은 그대로 적용·owner gzip-우선)")
        elif not raw_rejects:
            print(f"parquet rollup: no raw reject jsonl in {reject_dir} — skip")
        elif args.apply:
            n = rollup_reject_to_parquet(raw_rejects, reject_dir / REJECT_PARQUET_NAME)
            print(f"[APPLY] PARQUET rollup {reject_dir / REJECT_PARQUET_NAME} (rows={n})")
        else:
            print(f"[DRY-RUN] PARQUET rollup would write {reject_dir / REJECT_PARQUET_NAME} "
                  f"({len(raw_rejects)} raw partitions)")

    # 적용 대상 = (디렉토리, 정책) 목록. 모드 파티션 x log 클래스 정책 + reject_dir(모드 무관·측정).
    targets: list[tuple[Path, RetentionPolicy]] = []
    for mode in modes:
        partition = resolve_partition(mode, state_root=args.state_root, log_root=args.log_root)
        targets.extend((partition.log_dir, policy) for policy in DEFAULT_POLICIES)
    targets.append((reject_dir, REJECT_POLICY))
    targets.append((first5m_dir, FIRST5M_VOLUME_POLICY))

    mode_label = "DRY-RUN" if not args.apply else "APPLY"
    compressed = deleted = kept = skipped = 0
    for partition_dir, policy in targets:
        files = _collect(partition_dir, policy)
        for action in plan_partition_dir(files, policy, today=today):
            if action.op is RetentionOp.COMPRESS:
                compressed += 1
                print(f"[{mode_label}] COMPRESS {action.path}  ({action.reason})")
                if args.apply:
                    _compress(action.path)
            elif action.op is RetentionOp.DELETE:
                deleted += 1
                print(f"[{mode_label}] DELETE   {action.path}  ({action.reason})")
                if args.apply:
                    action.path.unlink()
            elif action.op is RetentionOp.KEEP:
                kept += 1
            else:  # SKIP_ACTIVE / SKIP_COMPRESSED
                skipped += 1

    print(
        f"retention {mode_label} done (today={today.isoformat()} modes={[m.value for m in modes]}): "
        f"compress={compressed} delete={deleted} keep={kept} skip={skipped}"
    )

    # 런타임 logs/ 프루닝 — 파티션 원장과 별개(최상위 로그파일 age 컷·2026-07-16 디스크풀 사고 재발 방지).
    log_deleted, log_freed = _prune_runtime_logs(
        Path(args.runtime_logs_dir),
        today=today, keep_days=args.runtime_logs_keep_days, apply=args.apply,
    )
    print(
        f"runtime-logs prune {mode_label}: deleted={log_deleted} "
        f"freed_mb={log_freed / 1_048_576:.1f} keep_days={args.runtime_logs_keep_days}"
    )

    # chart_series 불변 revision 스윕 — 미참조 ∧ 임계 초과만 삭제(위 스윕 절의 가드 ①~④).
    # data 루트는 --state-root 의 상위에서 유도한다: 실행 계층(state/observe/ledger/learning)이 한
    # data 루트의 형제라 루트 하나로 정합하고, tmp state-root 를 주는 테스트는 자동으로 tmp 안에 갇힌다.
    data_root = Path(args.data_root) if args.data_root else Path(args.state_root).parent
    bars_deleted, bars_freed = _sweep_chart_revisions(
        data_root,
        today=today, keep_days=args.chart_revision_keep_days, apply=args.apply,
    )
    # .done 마커는 실제 적용(--apply) 성공 시에만 기록(dry-run 은 미기록 — 다음에 실제 실행 가능).
    if args.apply:
        marker_dir.mkdir(parents=True, exist_ok=True)
        marker.write_text(
            f"compress={compressed} delete={deleted} keep={kept} skip={skipped} "
            f"bars_deleted={bars_deleted} bars_freed={bars_freed}\n",
            encoding="utf-8",
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
