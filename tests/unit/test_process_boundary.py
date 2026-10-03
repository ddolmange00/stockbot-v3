"""Architecture boundary guards: keyless surfaces hold no order capability, retired entry points stay deleted.

Static AST guards (no import side effects):
  - trade core never imports an operator surface except the in-process Telegram sink, and never the
    retired discord surface (resurrection guard);
  - the desk collector (``stockbot/surface/desk_sections`` + ``owner_requests``, run by the data jobs
    for the Rust desk) and the Telegram sink never import the order path (execution, risk, the runtime
    loops and the deleted runner / scan runner names), directly or transitively;
  - no surface or order/position graph imports a Toss adapter (the only Toss-key process is the Rust
    stock-broker-view);
  - those surfaces never signal processes or open a shell;
  - STR-25: the Python runner, loops, order paths, analysis worker, desk launcher, Toss pair, discord
    surface, the legacy dashboard (9101) with its surface export and native shell, and the fenced
    legacy writers it kept alive stay deleted, and the authority modules among them stay in
    RETIRED_MODULES."""
from __future__ import annotations

import ast
from pathlib import Path

_REPO_ROOT = Path(__file__).resolve().parents[2]
_TRADE_CORE_ROOT = _REPO_ROOT / "stockbot"
_DISCORD_SURFACE_ROOT = _REPO_ROOT / "stockbot" / "surface" / "discord"
_DESK_COLLECTOR_ROOT = _REPO_ROOT / "stockbot" / "surface" / "desk_sections"
_OWNER_REQUESTS = _REPO_ROOT / "stockbot" / "surface" / "owner_requests.py"
_TELEGRAM_SINK_ROOT = _REPO_ROOT / "stockbot" / "surface" / "telegram"
# STR-25: Python process entry points, order paths and the legacy desk replaced by the Rust services
# (stockctl children, stock-surface on 9120) are deleted. A file that comes back here is a second
# trading/launch/desk authority, so it fails test_retired_python_entry_points_stay_deleted (Rust
# supervisor markers catch a running one).
_RETIRED_PATHS = (
    "stockbot/app/runner.py",
    "stockbot/app/runtime/order_loop.py",
    "stockbot/app/runtime/observe_loop.py",
    "stockbot/app/runtime/main.py",
    "stockbot/app/runtime/live_boot.py",
    "stockbot/app/runtime/supervisor.py",
    "stockbot/app/runtime/runtime_watchdog.py",
    "stockbot/app/runtime/shadow_approval.py",
    "stockbot/app/runtime/control_requests.py",
    "stockbot/app/runtime/shadow_lifecycle.py",
    "stockbot/app/us_shadow_runner.py",
    "stockbot/app/us_order_runner.py",
    "stockbot/app/us_shadow_approval.py",
    "stockbot/app/scan/scan_runner.py",
    "stockbot/app/scan/scan_orchestration.py",
    "stockbot/app/scan/live_providers.py",
    "stockbot/execution",
    "stockbot/position/position_store.py",
    "stockbot/position/position_manager.py",
    "stockbot/risk/risk_engine.py",
    "stockbot/risk/kill_switch.py",
    "stockbot/risk/trading_arm.py",
    "stockbot/portfolio/core_rebalance.py",
    "stockbot/portfolio/us_core_rebalance.py",
    "stockbot/portfolio/us_cash_ledger.py",
    "scripts/restart_bot.py",
    "scripts/restart_bot.sh",
    "scripts/ops/stock_desk.py",
    "scripts/ops/stock_analysis_worker.py",
    # Legacy dashboard (9101) — the desk is the Rust stock-surface (9120, ui/desk); its export,
    # snapshot rebuild script, scenario-request worker and native shell went with it.
    "stockbot/surface/dashboard",
    "stockbot/surface/surface_export.py",
    "scripts/refresh_stock_desk.py",
    "scripts/evaluate_scenarios.py",
    "desktop",
    # Toss: the only Toss-key process is the Rust stock-broker-view (ARCHITECTURE §2).
    "stockbot/integrations/toss",
    "scripts/ops/toss_position_poller.py",
    "scripts/ops/toss_snapshot_consumer.py",
    "scripts/sync_toss_positions.py",
    # Discord surface (retired 2026-09-16); the operator surfaces are the desk and Telegram.
    "stockbot/surface/discord",
    # KIS WebSocket chart stream: the collector is the Rust stock-stream (stockctl [collector]).
    "stockbot/market_data/bars/kis_live_chart_stream.py",
    # Legacy KR live-scan enrichment adapters (STR-25 1-D2): their only consumer was the deleted
    # app/scan/live_providers; the KR scan is stock-host composition/scan.rs + discovery.rs.
    "stockbot/markets/kr/sources/kis_broker_provider.py",
    "stockbot/markets/kr/sources/kis_credit_provider.py",
    "stockbot/markets/kr/sources/kis_frgnmem_provider.py",
    "stockbot/markets/kr/sources/kis_intraday_provider.py",
    "stockbot/markets/kr/sources/kis_ranking.py",
    "stockbot/markets/kr/sources/krx_factor_provider.py",
    "stockbot/markets/kr/sources/krx_sector.py",
    "stockbot/markets/kr/sources/dart_piotroski_provider.py",
    "stockbot/markets/kr/market_context/kospi_regime_feed.py",
)
# Of the retired paths, the trading-authority modules must also stay named in RETIRED_MODULES.
_FENCED_RETIRED_ROOTS = (
    "stockbot/app/",
    "stockbot/execution/",
    "stockbot/position/",
    "stockbot/risk/",
    "stockbot/portfolio/",
)

# order-path package prefixes a keyless surface must never import (execution + risk, incl. the
# retired ``stockbot.risk.kill_switch``), plus the runtime loops / runner / scan entry points that
# transitively pulled the whole order graph (§3-J latent-coupling guard). ``stockbot.app.runtime.
# idle_policy`` is the one pure session-clock helper under ``app.runtime`` the desk collector reads
# (no loop, no store, no KIS key) — it is the only allowed name under that prefix.
_ORDER_PATH_PREFIXES = (
    "stockbot.execution",
    "stockbot.risk",
    "stockbot.app.runtime",
    "stockbot.app.runner",
    "stockbot.app.scan.scan_runner",
    "stockbot.app.scan.scan_orchestration",
)
_ALLOWED_UNDER_ORDER_PATH = frozenset({"stockbot.app.runtime.idle_policy"})

# The desk collector is a read projection producer: on top of the order path it must not run a
# scan, touch the scenario queue or reach the legacy position/portfolio graphs.
_DESK_FORBIDDEN_PREFIXES = (
    *_ORDER_PATH_PREFIXES,
    "stockbot.app.scan",
    "stockbot.scenario",
    "stockbot.position",
    "stockbot.portfolio",
    "stockbot.entry",
)
_TOSS_CAPABILITY_PREFIX = "stockbot.integrations.toss"


def _forbidden(module: str, prefixes: tuple[str, ...]) -> bool:
    if module in _ALLOWED_UNDER_ORDER_PATH:
        return False
    return any(module == p or module.startswith(p + ".") for p in prefixes)


def _desk_collector_files() -> list[Path]:
    return [*sorted(_DESK_COLLECTOR_ROOT.rglob("*.py")), _OWNER_REQUESTS]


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


def test_desk_collector_holds_no_order_capability():
    """The desk data job's producers import neither the order path nor a scan/queue/position graph."""
    offenders = {}
    for py in _desk_collector_files():
        hits = [m for m in _imported_modules(py) if _forbidden(m, _DESK_FORBIDDEN_PREFIXES)]
        if hits:
            offenders[py.relative_to(_REPO_ROOT).as_posix()] = hits
    assert not offenders, f"the desk collector must not import the order path: {offenders}"


def test_telegram_sink_holds_no_runtime_order_capability():
    """O-8: in-process sink 의 역방향 런타임 import 금지 — TYPE_CHECKING 타입 전용 import 는 허용."""
    offenders = {}
    for py in _TELEGRAM_SINK_ROOT.rglob("*.py"):
        hits = [m for m in _imported_modules(py, runtime_only=True)
                if _forbidden(m, _ORDER_PATH_PREFIXES)]
        if hits:
            offenders[py.relative_to(_REPO_ROOT).as_posix()] = hits
    assert not offenders, (
        f"telegram sink must not runtime-import the order path (TYPE_CHECKING-only allowed): {offenders}"
    )


def test_operator_surfaces_hold_no_toss_credential_or_client_capability():
    """Surfaces consume the redacted snapshot contract, never the credentialed adapter."""
    offenders = {}
    for py in [*_desk_collector_files(), *_TELEGRAM_SINK_ROOT.rglob("*.py")]:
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


def test_surfaces_cannot_signal_processes_or_run_a_shell():
    """Keyless surfaces never send a real signal, open a shell, exec or spawn.

    ``os.kill(pid, 0)`` (a liveness probe) is the only ``os.kill`` form allowed; real signals,
    ``os.system``/``exec*``/``spawn*``/``popen*`` and ``import signal`` are refused.
    """
    forbidden_os_calls = {"killpg", "system", "abort", "fork", "forkpty"}
    offenders: dict[str, list[str]] = {}
    scanned = 0
    for py in [*_desk_collector_files(), *_TELEGRAM_SINK_ROOT.rglob("*.py")]:
        scanned += 1
        tree = ast.parse(py.read_text(encoding="utf-8"), filename=str(py))
        hits: list[str] = []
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
                if not (
                    isinstance(signal_arg, ast.Constant)
                    and signal_arg.value == 0
                    and not isinstance(signal_arg.value, bool)
                ):
                    hits.append("os.kill with a real signal")
        if hits:
            offenders[py.relative_to(_REPO_ROOT).as_posix()] = hits
    assert not offenders, f"surfaces must not signal or shell out: {offenders}"
    assert scanned >= 3, "guard drift: the surface scan found almost no files"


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
    assert _DESK_COLLECTOR_ROOT.is_dir() and any(_DESK_COLLECTOR_ROOT.rglob("*.py")), (
        "no stockbot/surface/desk_sections/*.py found"
    )
    assert _OWNER_REQUESTS.is_file(), "stockbot/surface/owner_requests.py moved — update the guard"
    assert _TELEGRAM_SINK_ROOT.is_dir() and any(_TELEGRAM_SINK_ROOT.rglob("*.py")), (
        "no stockbot/surface/telegram/*.py found"
    )
    assert not (_REPO_ROOT / "stockbot" / "surface" / "desk").exists(), (
        "curses Desk was retired 2026-08-01 — a returning stockbot/surface/desk/ needs its own guards"
    )


def test_retired_python_entry_points_stay_deleted():
    """STR-25: deleted entry points/order paths/desk do not come back, and the import fence names them.

    Every retired authority module in the inventory must also be in ``RETIRED_MODULES`` so that a
    revived file is refused at import after the Rust cutover (the file check alone would only fail CI).
    """
    from stockbot.shared.legacy_retirement import RETIRED_MODULES

    revived = [rel for rel in _RETIRED_PATHS if (_REPO_ROOT / rel).exists()]
    assert not revived, f"retired Python entry points/order paths/desk are back: {revived}"
    unfenced = [
        rel for rel in _RETIRED_PATHS
        if rel.endswith(".py") and rel.startswith(_FENCED_RETIRED_ROOTS)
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


def test_keyless_surfaces_gain_no_transitive_order_capability():
    """표면의 **전이** order-path 도달은 0 이다.

    직접 import 가드(위)를 통과하고도 중간 모듈을 거쳐 실행/리스크 그래프에 닿으면 무주문 능력
    floor 는 이름뿐이다. 구 대시보드(9101)가 surface_export 를 거쳐 shadow 수명주기 그래프에 닿던
    부채(baseline 3파일)는 그 표면과 함께 삭제됐다 — 이제 예외 없이 0 이어야 한다.
    """
    reached: dict[str, list[str]] = {}
    for files, forbidden in (
        (list(_TELEGRAM_SINK_ROOT.rglob("*.py")), _ORDER_PATH_PREFIXES),
        (_desk_collector_files(), _DESK_FORBIDDEN_PREFIXES),
    ):
        for py in files:
            modules, parent = _transitive_modules(py)
            hits = [_chain(module, parent) for module in sorted(modules) if _forbidden(module, forbidden)]
            if hits:
                reached[py.relative_to(_REPO_ROOT).as_posix()] = hits
    assert not reached, f"표면 파일이 전이 order-path 능력을 얻었다: {reached}"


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
        if _forbidden(module, _ORDER_PATH_PREFIXES)
    ]
    assert not hits, f"core_book 계약이 order-path 에 닿았다: {hits}"
    assert modules, "BFS 가 아무 모듈도 못 따라갔다(스캔이 vacuous)"


def test_transitive_scan_is_not_vacuous(tmp_path):
    """가드 자기 검증: 합성 진입점이 끌어온 프로젝트 모듈의 전이 import 까지 BFS 가 따라가야 한다.

    ``core_book`` 은 ``stockbot.shared.paths`` 를 import 한다 — 진입점이 직접 부르지 않은 그 모듈이
    잡히지 않으면 BFS 가 죽은 것이고, 위 두 전이 가드는 조용히 통과한다.
    """
    entry = tmp_path / "entry.py"
    entry.write_text("import stockbot.shared.contracts.core_book\n", encoding="utf-8")
    reachable, parent = _transitive_modules(entry)
    assert "stockbot.shared.contracts.core_book" in reachable
    assert "stockbot.shared.paths" in reachable, "BFS 가 두 번째 단계를 따라가지 못했다(스캔이 vacuous)"
    assert _chain("stockbot.shared.paths", parent).startswith("stockbot.shared.contracts.core_book")
