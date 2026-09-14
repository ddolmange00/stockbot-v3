"""trade.infra.runtime.heartbeat + heartbeat_check — liveness heartbeat (P1-2).

검증 좌표(원칙 H): write/read 라운드트립·age 계산(naive→UTC·bad→None)·FAIL-SOFT(쓰기 실패 시 raise X)
· check_loop 상태머신(ok/stale/stopped/absent/unknown)·에피소드 dedup(같은 at_utc 1회)·복구 재무장.
shared/ 미접촉(tmp_path만). 네트워크 미접촉(FakeNotifier).
"""
from __future__ import annotations

import json
from datetime import UTC, datetime, timedelta

from stockbot.app.runtime import heartbeat as hb
from stockbot.app.runtime import heartbeat_check as hc
from stockbot.shared.utils.atomic_json import write_json


class _FakeNotifier:
    """Duck-typed TelegramNotifier: records sends instead of hitting the network."""

    def __init__(self, ok: bool = True) -> None:
        self.sent: list[str] = []
        self._ok = ok

    def send(self, text: str) -> bool:
        self.sent.append(text)
        return self._ok


def _write_hb(state_root, loop, *, status, at_utc, tick=1, pid=999):
    write_json(
        hb.heartbeat_path(state_root, loop),
        {"loop": loop, "status": status, "tick": tick, "pid": pid, "env": "paper", "at_utc": at_utc},
    )


_NOW = datetime(2026, 6, 12, 5, 0, 0, tzinfo=UTC)


# --------------------------------------------------------------------------- #
# heartbeat module
# --------------------------------------------------------------------------- #
def test_writer_then_read_roundtrip(tmp_path):
    writer = hb.make_heartbeat_writer(tmp_path, "order", env="paper")
    writer(7, hb.RUNNING)
    data = hb.read_heartbeat(tmp_path, "order")
    assert data is not None
    assert data["loop"] == "order"
    assert data["status"] == hb.RUNNING
    assert data["tick"] == 7
    assert data["env"] == "paper"
    assert isinstance(data["at_utc"], str)


def test_writer_appends_good_availability_only_for_current_manifest(tmp_path):
    import json
    import os

    from stockbot.app.runtime.availability import AvailabilityInputs, write_availability_inputs
    from stockbot.app.runtime.runtime_manifest import RuntimeIdentity, write_runtime_running

    write_runtime_running(
        tmp_path,
        mode="shadow",
        boot_id="boot-a",
        pid=os.getpid(),
        process_started_at_utc=_NOW.isoformat(),
        expected_loops=("observe",),
        expected_threads=("scan",),
        identity=RuntimeIdentity("code", "config", "schema", "deps", "roster"),
    )
    quality_now = datetime.now(UTC)
    write_availability_inputs(
        tmp_path,
        "observe",
        AvailabilityInputs(
            latest_data_at_utc=quality_now.isoformat(),
            reconcile_completed_at_utc=quality_now.isoformat(),
            reconcile_blocking_count=0,
            reconcile_divergence_count=0,
            order_attempts=0,
            outstanding_orders=0,
            order_telemetry_complete=True,
        ),
        boot_id="boot-a",
    )
    writer = hb.make_heartbeat_writer(tmp_path, "observe", env="paper")
    writer(1, hb.RUNNING)
    writer(1, hb.RUNNING)
    rows = []
    for path in tmp_path.glob("availability-*.jsonl"):
        rows.extend(json.loads(line) for line in path.read_text(encoding="utf-8").splitlines())
    assert [row["state"] for row in rows] == ["GOOD", "GOOD"]
    assert [row["seq"] for row in rows] == [1, 2]
    assert all(row["boot_id"] == "boot-a" for row in rows)


def test_writer_rejects_availability_inputs_owned_by_previous_boot(tmp_path):
    import json
    import os

    from stockbot.app.runtime.availability import AvailabilityInputs, write_availability_inputs
    from stockbot.app.runtime.runtime_manifest import RuntimeIdentity, write_runtime_running

    write_runtime_running(
        tmp_path,
        mode="shadow",
        boot_id="boot-new",
        pid=os.getpid(),
        process_started_at_utc=_NOW.isoformat(),
        expected_loops=("observe",),
        expected_threads=("scan",),
        identity=RuntimeIdentity("code", "config", "schema", "deps", "roster"),
    )
    quality_now = datetime.now(UTC)
    write_availability_inputs(
        tmp_path,
        "observe",
        AvailabilityInputs(
            latest_data_at_utc=quality_now.isoformat(),
            reconcile_completed_at_utc=quality_now.isoformat(),
            reconcile_blocking_count=0,
            reconcile_divergence_count=0,
            order_attempts=0,
            outstanding_orders=0,
            order_telemetry_complete=True,
        ),
        boot_id="boot-old",
    )

    hb.make_heartbeat_writer(tmp_path, "observe", env="paper")(0, hb.RUNNING)

    row = json.loads(next(tmp_path.glob("availability-*.jsonl")).read_text(encoding="utf-8").splitlines()[-1])
    assert row["boot_id"] == "boot-new"
    assert row["inputs"] == {}
    assert row["state"] == "UNKNOWN"


def test_read_absent_is_none(tmp_path):
    assert hb.read_heartbeat(tmp_path, "observe") is None


def test_read_malformed_is_none_not_crash(tmp_path):
    p = hb.heartbeat_path(tmp_path, "order")
    p.write_text("{not json", encoding="utf-8")
    assert hb.read_heartbeat(tmp_path, "order") is None


def test_age_seconds_basic_and_naive_and_bad():
    stamped = (_NOW - timedelta(seconds=42)).isoformat()
    assert abs(hb.heartbeat_age_seconds({"at_utc": stamped}, now=_NOW) - 42.0) < 0.01
    # naive (no offset) interpreted as UTC -> no crash, sensible age
    naive = (_NOW - timedelta(seconds=10)).replace(tzinfo=None).isoformat()
    assert abs(hb.heartbeat_age_seconds({"at_utc": naive}, now=_NOW) - 10.0) < 0.01
    assert hb.heartbeat_age_seconds({"at_utc": None}, now=_NOW) is None
    assert hb.heartbeat_age_seconds({"at_utc": "garbage"}, now=_NOW) is None
    assert hb.heartbeat_age_seconds({}, now=_NOW) is None


def test_writer_fail_soft_does_not_raise(tmp_path):
    # parent is a FILE → write_json's mkdir/replace fails → writer logs + swallows (never raises).
    blocker = tmp_path / "blocked"
    blocker.write_text("x", encoding="utf-8")
    writer = hb.make_heartbeat_writer(blocker, "order")  # heartbeat_path = blocked/heartbeat_order.json
    writer(1, hb.RUNNING)  # must not raise


# --------------------------------------------------------------------------- #
# heartbeat_check.check_loop — state machine + episode dedup
# --------------------------------------------------------------------------- #
def test_check_running_fresh_is_ok_no_alert(tmp_path):
    _write_hb(tmp_path, "order", status="running", at_utc=(_NOW - timedelta(seconds=5)).isoformat())
    n = _FakeNotifier()
    res = hc.check_loop(tmp_path, "order", threshold_sec=180.0, now=_NOW, notify=n)
    assert res.status == "ok"
    assert res.alerted is False
    assert n.sent == []


def test_check_running_stale_alerts_once(tmp_path):
    _write_hb(tmp_path, "order", status="running", at_utc=(_NOW - timedelta(seconds=400)).isoformat())
    n = _FakeNotifier()
    res = hc.check_loop(tmp_path, "order", threshold_sec=180.0, now=_NOW, notify=n)
    assert res.status == "stale"
    assert res.alerted is True
    assert len(n.sent) == 1
    assert "봇 응답 없음" in n.sent[0]
    # second run, SAME frozen heartbeat → episode dedup → no second alert
    res2 = hc.check_loop(tmp_path, "order", threshold_sec=180.0, now=_NOW, notify=n)
    assert res2.alerted is False
    assert len(n.sent) == 1


def test_check_stopped_is_silent_and_clears_marker(tmp_path):
    # first a stale alert writes a marker...
    _write_hb(tmp_path, "order", status="running", at_utc=(_NOW - timedelta(seconds=400)).isoformat())
    n = _FakeNotifier()
    hc.check_loop(tmp_path, "order", threshold_sec=180.0, now=_NOW, notify=n)
    assert hc._marker_path(tmp_path, "order").exists()
    # ...then a clean stop clears it and never alerts
    _write_hb(tmp_path, "order", status="stopped", at_utc=_NOW.isoformat())
    res = hc.check_loop(tmp_path, "order", threshold_sec=180.0, now=_NOW, notify=n)
    assert res.status == "stopped"
    assert res.alerted is False
    assert not hc._marker_path(tmp_path, "order").exists()
    assert len(n.sent) == 1  # no new send


def test_check_recovery_rearms_alert(tmp_path):
    n = _FakeNotifier()
    # episode 1: stale at t0 → alert
    _write_hb(tmp_path, "order", status="running", at_utc=(_NOW - timedelta(seconds=400)).isoformat())
    hc.check_loop(tmp_path, "order", threshold_sec=180.0, now=_NOW, notify=n)
    assert len(n.sent) == 1
    # recovery: a fresh stamp clears the marker
    _write_hb(tmp_path, "order", status="running", at_utc=_NOW.isoformat(), tick=2)
    hc.check_loop(tmp_path, "order", threshold_sec=180.0, now=_NOW, notify=n)
    assert not hc._marker_path(tmp_path, "order").exists()
    # episode 2: a NEW stale stamp (different at_utc) → alerts again (re-armed)
    later = _NOW + timedelta(seconds=600)
    _write_hb(tmp_path, "order", status="running", at_utc=(later - timedelta(seconds=400)).isoformat(), tick=3)
    hc.check_loop(tmp_path, "order", threshold_sec=180.0, now=later, notify=n)
    assert len(n.sent) == 2


def test_check_absent_heartbeat_is_silent(tmp_path):
    n = _FakeNotifier()
    res = hc.check_loop(tmp_path, "observe", threshold_sec=180.0, now=_NOW, notify=n)
    assert res.status == "absent"
    assert res.alerted is False
    assert n.sent == []


def test_check_unknown_status_no_alert(tmp_path):
    _write_hb(tmp_path, "order", status="weird", at_utc=(_NOW - timedelta(seconds=400)).isoformat())
    n = _FakeNotifier()
    res = hc.check_loop(tmp_path, "order", threshold_sec=180.0, now=_NOW, notify=n)
    assert res.status == "unknown"
    assert res.alerted is False
    assert n.sent == []


def test_check_no_notifier_still_marks_episode(tmp_path):
    # notify=None (disabled creds): still records the episode marker so a later run with creds dedups.
    _write_hb(tmp_path, "order", status="running", at_utc=(_NOW - timedelta(seconds=400)).isoformat())
    res = hc.check_loop(tmp_path, "order", threshold_sec=180.0, now=_NOW, notify=None)
    assert res.alerted is True
    assert hc._marker_path(tmp_path, "order").exists()


def test_check_send_failure_still_writes_marker(tmp_path):
    # P1-2 (Codex MAJOR): a notifier whose send raises must NOT crash the checker, and the attempt
    # must be recorded (sent=False) so the next run can RETRY.
    class _BoomNotifier:
        def send(self, text):
            raise RuntimeError("telegram down")

    _write_hb(tmp_path, "order", status="running", at_utc=(_NOW - timedelta(seconds=400)).isoformat())
    res = hc.check_loop(tmp_path, "order", threshold_sec=180.0, now=_NOW, notify=_BoomNotifier())
    assert res.alerted is True                       # did not crash
    marker = hc._marker_path(tmp_path, "order")
    assert marker.exists()                           # 시도 사실은 기록
    assert json.loads(marker.read_text(encoding="utf-8"))["sent"] is False


def test_failed_send_is_retried_next_run(tmp_path):
    """Codex 재검수 BLOCKER-4: 전송 실패는 dedup 되면 안 된다 — 죽은 봇은 heartbeat 가 갱신되지
    않아 frozen 이 그대로라, 실패분을 dedup 하면 **운영자 알림이 영구 0건**이 된다.

    구 계약("send 실패해도 dedup")은 스팸을 막으려던 것이나, 막아야 할 스팸은 *성공 후 반복*이지
    *미전송 재시도*가 아니다. 첫 run 이 실패하면 다음 run 이 반드시 다시 시도해야 한다.
    """
    sends: list[str] = []

    class _FlakyNotifier:
        """첫 호출 실패(False) → 두 번째 성공(True)."""

        def send(self, text):
            sends.append(text)
            return len(sends) > 1

    stale_at = (_NOW - timedelta(seconds=400)).isoformat()
    _write_hb(tmp_path, "order", status="running", at_utc=stale_at)
    n = _FlakyNotifier()

    r1 = hc.check_loop(tmp_path, "order", threshold_sec=180.0, now=_NOW, notify=n)
    assert r1.alerted is True and len(sends) == 1
    assert json.loads(hc._marker_path(tmp_path, "order").read_text(encoding="utf-8"))["sent"] is False

    # 봇이 여전히 죽어 있어 heartbeat(frozen)는 그대로 — 재시도되어야 한다.
    r2 = hc.check_loop(tmp_path, "order", threshold_sec=180.0, now=_NOW, notify=n)
    assert len(sends) == 2, "전송 실패분이 dedup 돼 재시도되지 않았다(봇 사망 알림 영구 누락)"
    assert r2.alerted is True
    assert json.loads(hc._marker_path(tmp_path, "order").read_text(encoding="utf-8"))["sent"] is True

    # 성공한 뒤에는 같은 에피소드를 반복 전송하지 않는다(스팸 방지는 유지).
    r3 = hc.check_loop(tmp_path, "order", threshold_sec=180.0, now=_NOW, notify=n)
    assert len(sends) == 2 and r3.alerted is False


# --------------------------------------------------------------------------- #
# safe_fire — side-channel call-site guard
# --------------------------------------------------------------------------- #
def test_safe_fire_calls_then_swallows_and_handles_none():
    calls = []
    hb.safe_fire(lambda a, b: calls.append((a, b)), 3, "running")
    assert calls == [(3, "running")]

    def _boom(*_):
        raise RuntimeError("callback exploded")

    hb.safe_fire(_boom, 1, "x")  # must NOT raise
    hb.safe_fire(None, 1, "x")   # None callback is a no-op


# ════════════ F-6(PLAN §6-1): 진행 심장(progress pulse) — 긴 틱 오탐 제거 ════════════
#
# heartbeat 는 틱 **완료 후**에만 발화했다 — 실측 틱이 수십 초~수 분(N·C 에 선형)이라 정상 틱이
# checker 임계(180s)를 넘겨 "봇 응답 없음" 오탐 + 진짜 hang 이 오탐에 묻혔다. 임계 상향은 진짜
# hang 감지를 늦추는 나쁜 트레이드(미탐 증가) → **루프 진행 자체에서 심장이 뛰게** 한다: 틱 내부의
# KIS 폴/manage 루프가 스로틀된 pulse 를 호출(기본 30s 간격) → hang granularity ≈ 1 KIS 콜 최악
# 48.5s + 30s < 180s = 임계 유지·오탐 0·미탐 없음. (데몬 스레드 심장은 메인 루프 hang 을 못 잡아 기각.)


def test_progress_pulse_throttles(tmp_path):
    from stockbot.app.runtime.heartbeat import make_progress_pulse

    fired: list[tuple[int, str]] = []
    clock = {"t": 0.0}
    pulse = make_progress_pulse(
        lambda n, status: fired.append((n, status)),
        min_interval_sec=30.0, mono_fn=lambda: clock["t"],
    )
    pulse(1)                    # 첫 호출 = 즉시 발화
    pulse(1)                    # 0s 경과 — 스로틀
    clock["t"] = 10.0
    pulse(1)                    # 10s — 스로틀
    clock["t"] = 31.0
    pulse(1)                    # 31s — 발화
    clock["t"] = 45.0
    pulse(2)                    # 14s — 스로틀 (틱 번호 바뀌어도 시간 기준)
    clock["t"] = 62.0
    pulse(2)                    # 발화
    assert fired == [(1, "running"), (1, "running"), (2, "running")]


def test_progress_pulse_none_heartbeat_is_noop():
    from stockbot.app.runtime.heartbeat import make_progress_pulse

    pulse = make_progress_pulse(None)
    pulse(1)  # no-op — 크래시 없음(heartbeat 미배선 경로)


def test_order_tick_pulses_inside_snapshot_poll(tmp_path):
    """배선(프로덕션 배치): 스냅샷 폴 루프가 심볼마다 progress 를 호출한다 — 틱이 길어도 심장이 뛴다."""
    import inspect

    from stockbot.app.runtime import order_loop as ol

    sync_src = inspect.getsource(ol._tick_sync)
    assert "progress" in sync_src, "_tick_sync 폴 루프에 진행 심장 미배선"
    protect_src = inspect.getsource(ol._tick_protect)
    assert "progress" in protect_src, "_tick_protect manage 루프에 진행 심장 미배선"
