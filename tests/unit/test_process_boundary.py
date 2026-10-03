"""Architecture boundary guards (S6): the trade CORE must stay decoupled from the discord SURFACE,
and the keyless discord surface must hold NO order capability.

Four one-way invariants, static AST guards:
  - CORE ↛ discord surface → ``test_trade_core_never_imports_discord_surface``. The discord bot runs
    as a SEPARATE keyless process (``surface.discord.main``); the trade daemon must never import it so
    it can run headless. (``surface.telegram`` is an in-process alert SINK the core DOES use — telegram
    is not a separate process, so core→telegram is deliberately NOT part of this boundary.)
  - discord surface ↛ order path → ``test_discord_surface_holds_no_order_capability``. The keyless
    surface (no KIS key — SurfaceEnvGuard) must never import the execution/risk modules
    (``trade.execute`` / ``trade.risk``, incl. ``trade.risk.kill_switch``): it reads shared
    contracts/measurement and drops request markers, but it structurally cannot place, size, or gate
    an order.
  - dashboard ↛ order path → ``test_dashboard_holds_no_order_capability`` (O-8 2026-07-19 — 감사가
    찾은 가드 사각). read-only 표면은 export 스냅샷 직독 + trade.shared/trade.learn 판독층만 소비.
  - telegram sink ↛ order path (RUNTIME) → ``test_telegram_sink_holds_no_runtime_order_capability``
    (O-8). telegram 은 in-process sink 라 코어가 그것을 import 하지만 역방향(sink 가 order-path 를
    런타임 import)은 금지 — 단 ``if TYPE_CHECKING:`` 블록의 타입 전용 import(순환 회피)는 런타임
    능력이 아니므로 제외하고 스캔한다.

This replaces the pre-S6 v3_trader↛v3_discord + trader↛thesis-store guards: the scanner and trader
are now ONE process (trade core), so those cross-process boundaries no longer exist — the meaningful
boundary is now core ↛ (separate) discord surface. Static scans — no import side effects.

2026-08-01 — curses Desk(``surface/desk/``) 은퇴로 Desk 표면이 웹(dashboard/) 하나가 됐다. desk 전용
가드 4종은 삭제가 아니라 **웹 기준으로 재조준**했다: 런처의 봇 기동 형태
(``test_web_desk_launcher_starts_the_runner_only_via_the_official_launcher``) · 코어가 표면을 import 하지
않음(``test_trade_core_imports_no_operator_surface_except_the_telegram_sink`` — 구 desk 전용 가드의
일반화) · 스냅샷 reader 단일 소유(``test_web_desk_reads_one_snapshot_through_a_single_reader_owner``) ·
프로세스 시그널/셸 금지(``test_web_desk_cannot_signal_processes_or_run_a_shell``).

2026-08-03 대표님 지시("앱 켜면 그냥 자동매매 배선 없이 ... 내가 자동매매 앱에서 on 누르면 그제서야
자동매매 시작")로 러너 수명의 **소유자가 앱 런처에서 데스크 토글로 이관**됐다. 그래서 프로세스
기동 가드가 두 개다 — 둘 다 "러너는 공식 런처(``scripts/restart_bot.sh``) 위임으로만 산다"는 같은
불변식을 지킨다:
  - ``test_web_desk_launcher_starts_the_runner_only_via_the_official_launcher`` — 앱 런처(opt-in
    ``--with-runner`` 경로)의 기동 형태 + 종료 능력 없음.
  - ``test_dashboard_controls_the_runner_only_through_the_official_launcher`` — 데스크 토글
    (``POST /api/control/bot``)의 기동/정지 형태. 러너 모듈 직접 spawn·전체 정지·sweep 금지.
  - ``test_analysis_worker_watchdog_starts_the_runner_only_via_the_official_launcher`` (W9,
    2026-09-05) — 분석 워커 러너 워치독 슬롯의 기동 형태. 죽은 러너 재기동 권한은 갖되 종료
    능력은 0이고, 운영자 상태(kill·진입 스위치)는 읽기 전용이다.
"""
from __future__ import annotations

import ast
from pathlib import Path

_REPO_ROOT = Path(__file__).resolve().parents[2]
_TRADE_CORE_ROOT = _REPO_ROOT / "stockbot"
_DISCORD_SURFACE_ROOT = _REPO_ROOT / "stockbot" / "surface" / "discord"
_DASHBOARD_ROOT = _REPO_ROOT / "stockbot" / "surface" / "dashboard"
_TELEGRAM_SINK_ROOT = _REPO_ROOT / "stockbot" / "surface" / "telegram"
# STR-25 S1: Python process entry points and order paths replaced by the Rust services (stockctl
# children) are deleted. A file that comes back here is a second trading/launch authority, so it fails
# test_retired_python_entry_points_stay_deleted (Rust supervisor markers catch a running one).
_RETIRED_PATHS = (
    "stockbot/app/runner.py",
    "stockbot/app/runtime/order_loop.py",
    "stockbot/app/runtime/observe_loop.py",
    "stockbot/app/runtime/main.py",
    "stockbot/app/runtime/live_boot.py",
    "stockbot/app/runtime/supervisor.py",
    "stockbot/app/runtime/runtime_watchdog.py",
    "stockbot/app/runtime/shadow_approval.py",
    "stockbot/app/us_shadow_runner.py",
    "stockbot/app/us_order_runner.py",
    "stockbot/app/us_shadow_approval.py",
    "stockbot/app/scan/scan_runner.py",
    "stockbot/app/scan/scan_orchestration.py",
    "stockbot/execution/brokers/kis_order_client.py",
    "stockbot/execution/us_kis_order_client.py",
    "stockbot/execution/order_state_machine.py",
    "stockbot/execution/us_shadow_book.py",
    "scripts/restart_bot.py",
    "scripts/restart_bot.sh",
    "scripts/ops/stock_desk.py",
    "scripts/ops/stock_analysis_worker.py",
)

# order-path package prefixes the keyless surface must never import (execution + risk, incl.
# ``stockbot.risk.kill_switch``). A surface import of any of these would breach the no-order-capability floor.
# The runtime loops / runner / scan entry-point + orchestration are included too: they transitively pull
# the whole order graph (and the runner holds the KIS-keyed env), so a surface import of any of them would
# smuggle order/KIS-scan capability past the two direct prefixes (§3-J latent-coupling guard). W5-I2 split
# scan_runner into a thin CLI (scan_runner) + the live/measurement scan assembly (scan_orchestration): the
# KIS-scan capability now lives in scan_orchestration, so it must be forbidden here too (scan_profile_resolver
# is pure enum mapping — no KIS/order capability — so it is deliberately NOT listed).
_ORDER_PATH_PREFIXES = (
    "stockbot.execution",
    "stockbot.risk",
    "stockbot.app.runtime",
    "stockbot.app.runner",
    "stockbot.app.scan.scan_runner",
    "stockbot.app.scan.scan_orchestration",
)

# Desk(웹)는 read projection 이라 order-path 위에 스캔 실행·시나리오 큐 mutation 도 금지한다.
_DESK_FORBIDDEN_PREFIXES = (
    *_ORDER_PATH_PREFIXES,
    "stockbot.app.scan",
    "stockbot.scenario.scenario_queue",
)
_TOSS_CAPABILITY_PREFIX = "stockbot.integrations.toss"


def _is_type_checking_if(node: ast.AST) -> bool:
    """``if TYPE_CHECKING:`` / ``if typing.TYPE_CHECKING:`` 분기 판별(런타임 미실행 블록)."""
    if not isinstance(node, ast.If):
        return False
    t = node.test
    return (isinstance(t, ast.Name) and t.id == "TYPE_CHECKING") or (
        isinstance(t, ast.Attribute) and t.attr == "TYPE_CHECKING"
    )


def _imported_modules(py: Path, *, runtime_only: bool = False) -> list[str]:
    """Fully-qualified absolute module names imported by ``py`` (``import x`` + ``from x import``).

    ``runtime_only=True`` 는 ``if TYPE_CHECKING:`` 분기의 body 를 스캔에서 제외한다(타입 전용
    import = 런타임 능력 아님 — telegram sink 가드가 사용). else 분기는 런타임 실행이므로 포함.
    """
    tree = ast.parse(py.read_text(encoding="utf-8"), filename=str(py))
    mods: list[str] = []

    def _visit_nodes(nodes) -> None:
        for child in nodes:
            if runtime_only and _is_type_checking_if(child):
                _visit_nodes(child.orelse)  # else 분기 = 런타임 — 포함(그 문장 자체도 import 일 수 있다)
                continue
            if isinstance(child, ast.Import):
                mods.extend(a.name for a in child.names)
            elif isinstance(child, ast.ImportFrom) and child.level == 0 and child.module:
                mods.append(child.module)
            _visit_nodes(ast.iter_child_nodes(child))

    _visit_nodes(ast.iter_child_nodes(tree))
    return mods


def test_trade_core_never_imports_discord_surface():
    offenders = {}
    for py in _TRADE_CORE_ROOT.rglob("*.py"):
        if _DISCORD_SURFACE_ROOT in py.parents:
            continue  # the discord surface itself is not the core
        hits = [m for m in _imported_modules(py)
                if m == "stockbot.surface.discord" or m.startswith("stockbot.surface.discord.")]
        if hits:
            offenders[py.relative_to(_REPO_ROOT).as_posix()] = hits
    assert not offenders, (
        f"trade core must not import the separate keyless discord surface (headless boundary): {offenders}"
    )


def test_discord_surface_holds_no_order_capability():
    offenders = {}
    for py in _DISCORD_SURFACE_ROOT.rglob("*.py"):
        hits = [m for m in _imported_modules(py)
                if any(m == p or m.startswith(p + ".") for p in _ORDER_PATH_PREFIXES)]
        if hits:
            offenders[py.relative_to(_REPO_ROOT).as_posix()] = hits
    assert not offenders, (
        f"keyless discord surface must not import the order path (stockbot.execution / stockbot.risk): {offenders}"
    )


def test_dashboard_holds_no_order_capability():
    """O-8: read-only 대시보드는 order-path 를 절대 import 하지 않는다(export 직독 + shared/learn 만)."""
    offenders = {}
    for py in _DASHBOARD_ROOT.rglob("*.py"):
        hits = [m for m in _imported_modules(py)
                if any(m == p or m.startswith(p + ".") for p in _ORDER_PATH_PREFIXES)]
        if hits:
            offenders[py.relative_to(_REPO_ROOT).as_posix()] = hits
    assert not offenders, (
        f"read-only dashboard must not import the order path: {offenders}"
    )


def test_telegram_sink_holds_no_runtime_order_capability():
    """O-8: in-process sink 의 역방향 런타임 import 금지 — TYPE_CHECKING 타입 전용 import 는 허용."""
    offenders = {}
    for py in _TELEGRAM_SINK_ROOT.rglob("*.py"):
        hits = [m for m in _imported_modules(py, runtime_only=True)
                if any(m == p or m.startswith(p + ".") for p in _ORDER_PATH_PREFIXES)]
        if hits:
            offenders[py.relative_to(_REPO_ROOT).as_posix()] = hits
    assert not offenders, (
        f"telegram sink must not runtime-import the order path (TYPE_CHECKING-only allowed): {offenders}"
    )


def test_operator_surfaces_hold_no_toss_credential_or_client_capability():
    """Surfaces consume the redacted snapshot contract, never the credentialed adapter."""
    offenders = {}
    for root in (_DISCORD_SURFACE_ROOT, _DASHBOARD_ROOT, _TELEGRAM_SINK_ROOT):
        for py in root.rglob("*.py"):
            hits = [
                module for module in _imported_modules(py, runtime_only=True)
                if module == _TOSS_CAPABILITY_PREFIX
                or module.startswith(_TOSS_CAPABILITY_PREFIX + ".")
            ]
            if hits:
                offenders[py.relative_to(_REPO_ROOT).as_posix()] = hits
    assert not offenders, f"operator surfaces must read only the redacted Toss snapshot: {offenders}"


def test_order_and_position_management_graphs_cannot_import_toss_adapter():
    """A manual external snapshot can never become bot-owned through a reverse import."""
    offenders = {}
    for root in (
        _REPO_ROOT / "stockbot" / "execution",
        _REPO_ROOT / "stockbot" / "risk",
        _REPO_ROOT / "stockbot" / "position",
        _REPO_ROOT / "stockbot" / "entry",
        _REPO_ROOT / "stockbot" / "app" / "runtime",
    ):
        for py in root.rglob("*.py"):
            hits = [
                module for module in _imported_modules(py, runtime_only=True)
                if module == _TOSS_CAPABILITY_PREFIX
                or module.startswith(_TOSS_CAPABILITY_PREFIX + ".")
            ]
            if hits:
                offenders[py.relative_to(_REPO_ROOT).as_posix()] = hits
    assert not offenders, f"execution graph must not import the Toss adapter: {offenders}"


def test_toss_adapter_holds_no_order_or_risk_imports():
    toss_root = _REPO_ROOT / "stockbot" / "integrations" / "toss"
    offenders = {}
    for py in toss_root.rglob("*.py"):
        hits = [
            module for module in _imported_modules(py, runtime_only=True)
            if module == "stockbot.execution" or module.startswith("stockbot.execution.")
            or module == "stockbot.risk" or module.startswith("stockbot.risk.")
        ]
        if hits:
            offenders[py.relative_to(_REPO_ROOT).as_posix()] = hits
    assert not offenders, f"Toss read adapter must contain no order/risk dependency: {offenders}"


def test_toss_sync_script_is_a_separate_process_without_runtime_or_surface_imports():
    script = _REPO_ROOT / "scripts" / "sync_toss_positions.py"
    forbidden = (
        "stockbot.execution", "stockbot.risk", "stockbot.app.runner", "stockbot.app.runtime",
        "stockbot.surface",
    )
    hits = [
        module for module in _imported_modules(script, runtime_only=True)
        if any(module == prefix or module.startswith(prefix + ".") for prefix in forbidden)
    ]
    assert not hits, f"isolated Toss sync script imported forbidden capability: {hits}"


def _module_string_constants(tree: ast.Module) -> dict[str, str]:
    """모듈 최상단의 ``NAME = "문자열"`` 상수 맵(argv 원소를 상수로 뽑아둔 코드를 해석하기 위함)."""
    return {
        target.id: node.value.value
        for node in tree.body
        if isinstance(node, ast.Assign) and isinstance(node.value, ast.Constant)
        for target in node.targets
        if isinstance(target, ast.Name) and isinstance(node.value.value, str)
    }


def _string_list_literals(tree: ast.Module) -> list[list[str]]:
    """소스 안의 "문자열 리스트 리터럴"(argv 후보). 원소가 모듈 문자열 상수 참조여도 해석한다.

    해석 불가 원소(변수·f-string 등)는 ``<unresolved>`` 로 남긴다 — 리스트를 통째로 버리면 가드가
    조용히 vacuous 해지므로, 남겨서 아래 토큰 검사·argv 일치 검사에 그대로 걸리게 한다."""
    constants = _module_string_constants(tree)
    out: list[list[str]] = []
    for node in ast.walk(tree):
        if not isinstance(node, ast.List) or not node.elts:
            continue
        texts: list[str] = []
        for element in node.elts:
            if isinstance(element, ast.Constant) and isinstance(element.value, str):
                texts.append(element.value)
            elif isinstance(element, ast.Name) and element.id in constants:
                texts.append(constants[element.id])
            else:
                texts.append("<unresolved>")
        if any(text != "<unresolved>" for text in texts):
            out.append(texts)
    return out


def test_dashboard_controls_the_runner_only_through_the_official_launcher():
    """데스크 자동매매 토글(``POST /api/control/bot``, owner 2026-08-03)의 프로세스 조작 형태.

    대시보드는 이제 러너를 **켜고 끌 수 있다**. 그 능력이 안전하려면 형태가 정확해야 한다 —
    수명 소유자는 여전히 공식 런처 하나이고 대시보드는 그것을 부르기만 해야 한다.

      ① 러너 모듈 직접 spawn 금지(``trade.infra.*``·``scan_runner``·``launchctl`` 을 실행하는 argv
         리터럴 0). PID 원장·중복 spawn 거부·즉사 감지·graceful 종료는 전부 런처 소유다.
      ② 런처 호출 argv 는 정확히 둘(``start`` / ``stop trade_runner``)뿐이다. 특히 정지는 **데몬
         이름을 지정**해야 한다 — 인자 없는 ``stop``/``sweep``/``--force`` 는 discord 표면까지
         죽이거나 무인 세션을 살상한다(대시보드 권한 밖).
      ③ 대시보드는 프로세스에 직접 시그널을 보내지 않는다(그 가드는
         ``test_web_desk_cannot_signal_processes_or_run_a_shell`` 가 별도로 강제).
    """
    allowed_launcher_argvs = [
        ["python", "scripts/restart_bot.py", "start"],
        ["python", "scripts/restart_bot.py", "stop", "trade_runner"],
    ]
    literals: dict[str, list[list[str]]] = {}
    for py in _DASHBOARD_ROOT.rglob("*.py"):
        found = _string_list_literals(ast.parse(py.read_text(encoding="utf-8"), filename=str(py)))
        if found:
            literals[py.relative_to(_REPO_ROOT).as_posix()] = found

    direct_runner = {
        path: [argv for argv in argvs
               if any("stockbot.app." in text or "scan_runner" in text or "launchctl" in text
                      for text in argv)]
        for path, argvs in literals.items()
    }
    direct_runner = {path: hits for path, hits in direct_runner.items() if hits}
    assert not direct_runner, (
        f"dashboard must never spawn the runner directly — delegate to the launcher: {direct_runner}"
    )

    delegations = [argv for argvs in literals.values() for argv in argvs
                   if any("restart_bot" in text for text in argv)]
    assert delegations, "guard drift: the dashboard no longer delegates to scripts/restart_bot.py"
    unexpected = [argv for argv in delegations if argv not in allowed_launcher_argvs]
    assert not unexpected, (
        f"dashboard may only call the launcher as start / stop trade_runner: {unexpected}"
    )
    assert sorted(map(tuple, delegations)) == sorted(map(tuple, allowed_launcher_argvs)), (
        f"both launcher argvs (start · stop trade_runner) must stay wired: {delegations}"
    )


def test_trade_core_imports_no_operator_surface_except_the_telegram_sink():
    """구 ``surface.desk`` 전용 가드의 일반화(2026-08-01 은퇴).

    표면은 별도 프로세스이고 코어는 headless 로 돌아야 한다. 유일한 예외가 in-process 알림 sink
    (``surface.telegram``)이므로, 그 외 ``surface.*`` 를 코어가 import 하면 red 다 — 은퇴한 desk 가
    다시 들어오는 경로도 이 한 줄로 막힌다.
    """
    offenders = {}
    for py in _TRADE_CORE_ROOT.rglob("*.py"):
        hits = [
            module for module in _imported_modules(py)
            if (module == "surface" or module.startswith("surface."))
            and not (module == "stockbot.surface.telegram" or module.startswith("stockbot.surface.telegram."))
        ]
        if hits:
            offenders[py.relative_to(_REPO_ROOT).as_posix()] = hits
    assert not offenders, f"trade core must not import an operator surface process: {offenders}"


def test_web_desk_reads_one_snapshot_through_a_single_reader_owner():
    """구 ``surface/desk/state.py`` 단일 reader 가드의 웹 이관판.

    표면 스냅샷 판독 경로가 둘로 갈라지면 화면마다 다른 진실이 생긴다(§7-8③ SSOT). 대시보드 안에서
    ``SurfaceReader`` 를 소유하는 파일은 라우트 조립 지점 하나여야 하고, 스캔 실행·시나리오 큐
    mutation 은 어느 파일에서도 import 되지 않는다.
    """
    offenders = {}
    reader_owners = []
    for py in _DASHBOARD_ROOT.rglob("*.py"):
        modules = _imported_modules(py)
        hits = [
            module for module in modules
            if any(
                module == prefix or module.startswith(prefix + ".")
                for prefix in _DESK_FORBIDDEN_PREFIXES
            )
        ]
        if hits:
            offenders[py.relative_to(_REPO_ROOT).as_posix()] = hits
        if "stockbot.surface.dashboard.surface_reader" in modules:
            reader_owners.append(py.relative_to(_REPO_ROOT).as_posix())
    assert not offenders, f"web desk must project, not run scans or mutate the queue: {offenders}"
    assert reader_owners == ["stockbot/surface/dashboard/app.py"]


def test_web_desk_cannot_signal_processes_or_run_a_shell():
    """구 ``surface/desk`` process-control 가드의 웹 이관판.

    대시보드는 운영 페이지 때문에 ``git`` 같은 조회 명령을 띄우지만, **프로세스에 실제 시그널을
    보내거나 셸을 여는 능력**은 가지면 안 된다. 생사 확인은 공통 read-only
    ``process_probe`` 에 위임하고, 진짜 시그널·``os.system``·``exec``/``spawn``·``import signal`` 은 금지.
    """
    forbidden_os_calls = {"killpg", "system", "abort", "fork", "forkpty"}
    offenders: dict[str, list[str]] = {}
    liveness_probes = 0
    for py in _DASHBOARD_ROOT.rglob("*.py"):
        tree = ast.parse(py.read_text(encoding="utf-8"), filename=str(py))
        hits: list[str] = []
        modules = _imported_modules(py)
        if "stockbot.shared.utils.process_probe" in modules:
            liveness_probes += 1
        if any(module == "signal" for module in _imported_modules(py)):
            hits.append("import signal")
        for node in ast.walk(tree):
            if not isinstance(node, ast.Call) or not isinstance(node.func, ast.Attribute):
                continue
            attr = node.func.attr
            owner = node.func.value
            if not isinstance(owner, ast.Name) or owner.id != "os":
                continue
            if attr in forbidden_os_calls or attr.startswith(("exec", "spawn", "popen")):
                hits.append(f"os.{attr}")
            elif attr == "kill":
                signal_arg = node.args[1] if len(node.args) > 1 else None
                if (
                    isinstance(signal_arg, ast.Constant)
                    and signal_arg.value == 0
                    and not isinstance(signal_arg.value, bool)
                ):
                    liveness_probes += 1
                else:
                    hits.append("os.kill with a real signal")
        if hits:
            offenders[py.relative_to(_REPO_ROOT).as_posix()] = hits
    assert not offenders, f"web desk must not signal or shell out: {offenders}"
    assert liveness_probes >= 1, (
        "guard drift: expected a dashboard reader to use the cross-platform process_probe"
    )


def test_type_checking_exclusion_is_not_vacuous(tmp_path):
    """가드 자기 검증: TYPE_CHECKING 분기의 import 는 전체 스캔에만 잡히고 runtime_only 스캔에서만
    제외되며, else 분기는 런타임으로 남는다 — 제외 로직이 죽으면(전부 제외/전부 포함) 여기서 red."""
    sample = tmp_path / "sample.py"
    sample.write_text(
        "\n".join([
            "from typing import TYPE_CHECKING",
            "import stockbot.shared.paths",
            "if TYPE_CHECKING:",
            "    from stockbot.execution.order_state_machine import OrderRecord",
            "else:",
            "    from stockbot.risk import kill_switch",
            "",
        ]),
        encoding="utf-8",
    )
    full = _imported_modules(sample)
    runtime = _imported_modules(sample, runtime_only=True)
    assert "stockbot.execution.order_state_machine" in full
    assert "stockbot.execution.order_state_machine" not in runtime
    assert {"stockbot.shared.paths", "stockbot.risk"} <= set(runtime)


def test_boundary_scans_are_not_vacuous():
    # guard against a silent no-op: a wrong root would make rglob empty → the boundary tests would
    # trivially pass. Pin that all roots actually contain sources to inspect.
    assert _TRADE_CORE_ROOT.is_dir() and any(_TRADE_CORE_ROOT.rglob("*.py")), "no stockbot/*.py found"
    assert _DISCORD_SURFACE_ROOT.is_dir() and any(_DISCORD_SURFACE_ROOT.rglob("*.py")), (
        "no stockbot/surface/discord/*.py found"
    )
    assert _DASHBOARD_ROOT.is_dir() and any(_DASHBOARD_ROOT.rglob("*.py")), "no dashboard/*.py found"
    assert _TELEGRAM_SINK_ROOT.is_dir() and any(_TELEGRAM_SINK_ROOT.rglob("*.py")), (
        "no stockbot/surface/telegram/*.py found"
    )
    assert not (_REPO_ROOT / "stockbot" / "surface" / "desk").exists(), (
        "curses Desk was retired 2026-08-01 — a returning stockbot/surface/desk/ needs its own guards"
    )


def test_retired_python_entry_points_stay_deleted():
    """STR-25 S1: deleted entry points/order paths do not come back, and the import fence still names them.

    Every retired ``stockbot`` module in the inventory must also be in ``RETIRED_MODULES`` so that a
    revived file is refused at import after the Rust cutover (the file check alone would only fail CI).
    """
    from stockbot.shared.legacy_retirement import RETIRED_MODULES

    revived = [rel for rel in _RETIRED_PATHS if (_REPO_ROOT / rel).exists()]
    assert not revived, f"retired Python entry points/order paths are back: {revived}"
    unfenced = [
        rel for rel in _RETIRED_PATHS
        if rel.startswith("stockbot/")
        and rel.removesuffix(".py").replace("/", ".") not in RETIRED_MODULES
    ]
    assert not unfenced, f"retired modules missing from RETIRED_MODULES: {unfenced}"


# ── 전이 import 가드(SA-S3-8) ──────────────────────────────────────────────────────────
# 위 가드들은 **직접 import** 만 본다. "A 가 order-path 를 직접 안 부르지만 B 를 부르고 B 가 부른다"는
# 경로는 그대로 통과한다 — 실제 능력은 전이 폐포에 있으므로 BFS 로 한 단계 더 본다.

def _repo_module_path(module: str) -> Path | None:
    """프로젝트-내 모듈명 → 소스 파일(패키지면 ``__init__.py``). 외부/미존재면 None."""
    parts = module.split(".")
    if not parts or parts[0] not in {"stockbot", "scripts"}:
        return None
    direct = _REPO_ROOT.joinpath(*parts).with_suffix(".py")
    if direct.is_file():
        return direct
    package = _REPO_ROOT.joinpath(*parts, "__init__.py")
    return package if package.is_file() else None


def _transitive_modules(entry: Path, *, max_nodes: int = 4000) -> tuple[set[str], dict[str, str]]:
    """``entry`` 에서 도달 가능한 프로젝트-내 모듈 전부 + 각 모듈을 처음 끌어온 부모(경로 재구성용).

    런타임 능력만 본다(``if TYPE_CHECKING:`` 제외). 외부 패키지는 따라가지 않는다(우리 경계가 아니다).
    """
    seen: set[str] = set()
    parent: dict[str, str] = {}
    frontier: list[tuple[str, Path]] = [("<entry>", entry)]
    while frontier and len(seen) < max_nodes:
        owner, path = frontier.pop()
        try:
            modules = _imported_modules(path, runtime_only=True)
        except (OSError, SyntaxError):
            continue
        for module in modules:
            if module in seen:
                continue
            child = _repo_module_path(module)
            if child is None:
                continue
            seen.add(module)
            parent[module] = owner
            frontier.append((module, child))
    return seen, parent


def _chain(module: str, parent: dict[str, str]) -> str:
    hops = [module]
    while parent.get(hops[-1]) not in (None, "<entry>"):
        hops.append(parent[hops[-1]])
    return " → ".join(reversed(hops))


# 전이 폐포에서 **이미** order-path 에 닿는 표면 파일들(실측 baseline · KP-3d 이전부터 존재).
# 근본 원인 = ``stockbot/surface/dashboard/shadow_perf_reader`` 가 ``stockbot.surface.surface_export`` 를 import 하고 그것이
# 스캔·shadow 수명주기 그래프를 통째로 끌어온다(HEAD 커밋 기준 이미 그렇다). 직접 import 가드는
# 이것을 못 보고 통과시킨다 — 그래서 여기 **명시적으로 적어** 부채를 보이게 하고, 목록이 **늘어나면**
# red 로 만든다(새 파일이 order-path 능력을 얻는 것을 막는 것이 이 가드의 실효다).
# 해소는 표면 reader 가 export producer 대신 산출 파일만 읽도록 바꾸는 별도 작업 소관이다.
_KNOWN_TRANSITIVE_ORDER_REACH = {
    "stockbot/surface/dashboard/app.py",
    "stockbot/surface/dashboard/portfolio_reader.py",
    "stockbot/surface/dashboard/shadow_perf_reader.py",
}


def test_keyless_surfaces_gain_no_new_transitive_order_capability():
    """표면의 **전이** order-path 도달 파일 집합이 늘어나지 않는다(baseline 회귀 락).

    직접 import 가드(위)를 통과하고도 중간 모듈을 거쳐 실행/리스크 그래프에 닿으면 무주문 능력
    floor 는 이름뿐이다. 기존 breach 는 :data:`_KNOWN_TRANSITIVE_ORDER_REACH` 에 적어 두고(부채를
    숨기지 않는다), **새로 늘어난 파일만** 실패시킨다. 실패 메시지는 어떤 사슬로 닿았는지 그대로 보여준다.
    """
    reached: dict[str, list[str]] = {}
    for root, forbidden in (
        (_DISCORD_SURFACE_ROOT, _ORDER_PATH_PREFIXES),
        (_DASHBOARD_ROOT, _DESK_FORBIDDEN_PREFIXES),
    ):
        for py in root.rglob("*.py"):
            modules, parent = _transitive_modules(py)
            hits = [
                _chain(module, parent) for module in sorted(modules)
                if any(module == p or module.startswith(p + ".") for p in forbidden)
            ]
            if hits:
                reached[py.relative_to(_REPO_ROOT).as_posix()] = hits
    new = {path: chains for path, chains in reached.items()
           if path not in _KNOWN_TRANSITIVE_ORDER_REACH}
    assert not new, f"표면 파일이 새로 전이 order-path 능력을 얻었다: {new}"
    stale = _KNOWN_TRANSITIVE_ORDER_REACH - set(reached)
    assert not stale, (
        f"baseline 이 낡았다 — 이 파일들은 더 이상 order-path 에 닿지 않는다(목록에서 제거): {stale}"
    )


def test_the_core_book_contract_holds_no_transitive_order_capability():
    """KP-3d 신설 계약(``trade.shared.contracts.core_book``)은 전이적으로도 완전히 깨끗하다.

    이 모듈은 표면·집행기·회계가 모두 import 하는 공용 계약이라, 여기서 order-path 가 새면 세 소비자가
    한꺼번에 능력을 얻는다. baseline 예외 없이 **0** 이어야 한다.
    """
    modules, parent = _transitive_modules(
        _REPO_ROOT / "stockbot" / "shared" / "contracts" / "core_book.py"
    )
    hits = [
        _chain(module, parent) for module in sorted(modules)
        if any(module == p or module.startswith(p + ".") for p in _ORDER_PATH_PREFIXES)
    ]
    assert not hits, f"core_book 계약이 order-path 에 닿았다: {hits}"
    assert modules, "BFS 가 아무 모듈도 못 따라갔다(스캔이 vacuous)"


def test_transitive_scan_is_not_vacuous():
    """가드 자기 검증: shadow 수명주기에서 출발하면 order-path 가 **당연히** 잡혀야 한다(BFS 가 죽으면 red)."""
    reachable, _parent = _transitive_modules(
        _REPO_ROOT / "stockbot" / "app" / "runtime" / "shadow_lifecycle.py"
    )
    assert any(
        module.startswith("stockbot.execution") or module.startswith("stockbot.risk")
        for module in reachable
    ), "BFS 가 프로젝트-내 모듈을 하나도 못 따라갔다(스캔이 vacuous)"
    assert len(reachable) > 20


# ── 토스 프로세스 분리(GPT-AUTO-CHECK-0011 P1 · ARCHITECTURE §2 목표 프로세스 모델) ──────────
# 자격증명을 가진 폴러가 표면 writer(``scripts.refresh_stock_desk`` → ``surface_export``)를 import
# 하면 매매 객체 그래프 전체(실측 375 프로젝트 모듈 · ``stockbot.execution``·``stockbot.risk`` 포함)가
# 브로커 키를 쥔 한 프로세스에 올라온다. 후속(원장·자본·표면)은 무키 소비자가 소유하고, 둘은
# durable 마커(``data/state/toss_followup_requests``)로만 이어진다.
_TOSS_POLLER = _REPO_ROOT / "scripts" / "ops" / "toss_position_poller.py"
_TOSS_CONSUMER = _REPO_ROOT / "scripts" / "ops" / "toss_snapshot_consumer.py"
_TOSS_POLLER_FORBIDDEN = (
    *_ORDER_PATH_PREFIXES,
    "stockbot.app",
    "stockbot.surface.surface_export",
    "stockbot.surface.dashboard",
    "stockbot.surface.discord",
    "stockbot.surface.telegram",
    "stockbot.strategies",
    "stockbot.scenario",
    "stockbot.entry",
    "stockbot.position",
    "stockbot.learning",
    "stockbot.structure",
    "scripts.refresh_stock_desk",
)
# 폴러가 써도 되는 유일한 표면 모듈 = 요청 마커 프리미티브(파일 write/consume 계약 하나, 폐포 5).
# 표면 로직·주문 능력이 없고 러너·대시보드가 같이 쓰는 SSOT 라 복제하지 않는다.
_TOSS_POLLER_ALLOWED_SURFACE = {"stockbot.surface.surface_requests"}
# 분리 후 실측(2026-09-23): 폴러 30 · 소비자 372. 폴러 쪽만 상한을 건다 — 소비자는 표면 writer 를
# 소유하는 쪽이라 무거운 것이 정상이고, 그 무거움이 키 없는 프로세스에 있는 것이 이 분리의 목적이다.
_TOSS_POLLER_MODULE_CEILING = 60


def test_toss_poller_is_a_thin_credentialed_process():
    """자격증명 보유 프로세스의 **전이** import 폐포에 매매·표면 그래프가 없다."""
    modules, parent = _transitive_modules(_TOSS_POLLER)
    assert modules, "BFS 가 아무 모듈도 못 따라갔다(스캔이 vacuous)"
    hits = [
        _chain(module, parent) for module in sorted(modules)
        if any(module == p or module.startswith(p + ".") for p in _TOSS_POLLER_FORBIDDEN)
    ]
    assert not hits, f"토스 폴러가 무거운/주문 그래프에 닿았다: {hits}"
    surface = {
        module for module in modules
        if module == "stockbot.surface" or module.startswith("stockbot.surface.")
    }
    assert surface <= _TOSS_POLLER_ALLOWED_SURFACE, (
        f"토스 폴러가 허용 밖 표면 모듈을 끌어왔다: {sorted(surface - _TOSS_POLLER_ALLOWED_SURFACE)}"
    )
    assert len(modules) <= _TOSS_POLLER_MODULE_CEILING, (
        f"토스 폴러 폐포가 다시 커졌다({len(modules)}) — 후속은 소비자 쪽에 둔다"
    )


def test_toss_follow_up_consumer_holds_no_credential_capability():
    """무키 소비자는 토스 어댑터·자격증명 로더에 **전이적으로도** 닿지 않는다(스냅샷만 읽는다)."""
    modules, parent = _transitive_modules(_TOSS_CONSUMER)
    assert modules, "BFS 가 아무 모듈도 못 따라갔다(스캔이 vacuous)"
    forbidden = (_TOSS_CAPABILITY_PREFIX, "scripts.sync_toss_positions", "scripts.ops")
    hits = [
        _chain(module, parent) for module in sorted(modules)
        if any(module == p or module.startswith(p + ".") for p in forbidden)
    ]
    assert not hits, f"후속 소비자가 자격증명 능력에 닿았다: {hits}"


def test_the_two_toss_processes_are_joined_only_by_a_durable_marker():
    """폴러 ↛ 소비자 · 소비자 ↛ 폴러. 유일한 결합 = 같은 마커 디렉토리 계약."""
    poller_modules, _ = _transitive_modules(_TOSS_POLLER)
    consumer_modules, _ = _transitive_modules(_TOSS_CONSUMER)
    assert "scripts.ops.toss_snapshot_consumer" not in poller_modules
    assert "scripts.ops.toss_position_poller" not in consumer_modules
    contract = "stockbot.shared.paths"
    assert contract in poller_modules and contract in consumer_modules, (
        "두 프로세스가 같은 경로 SSOT 를 쓰지 않는다(마커 디렉토리 리터럴 복제 위험)"
    )
    for path in (_TOSS_POLLER, _TOSS_CONSUMER):
        assert "toss_followup_requests_dir" in path.read_text(encoding="utf-8"), (
            f"{path.name} 이 핸드오프 마커 계약을 쓰지 않는다"
        )
