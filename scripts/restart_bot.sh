#!/usr/bin/env bash
#
# STOCKBOT V3 봇 런처 — start / stop / status / force / restart / scan
# (CRYPTO_PROJECT/scripts/restart_bot.sh 의 UX 모델: PID 추적·SIGKILL 강제·상태 조회)
#
# ── S4-6c2 단일 러너 ─────────────────────────────────────────────────────────
#  이제 매매 시스템 전체가 **단일 trade 프로세스**(python -m stockbot.app.runner)로 돈다:
#    • trade tick(shadow=observe | live=order, env TRADE_MODE 게이트)
#    • 스캔(SCAN_SLOTS 스케줄러)이 러너 **in-process 스레드**로 흡수됨 — 별도 scan 프로세스/
#      bash scheduler 없음. 러너가 같은 프로세스라 스캔↔트레이드가 같은 DATA_STATE_DIR 공유.
#  운영 표면 = 대시보드 + 텔레그램(코어 in-process 알림 sink). discord 봇은 대표님 2026-09-16
#  지시로 폐기 — 기동 목록에서 뺐다(코드는 남아 있고 이름을 지정할 때만 뜬다).
#
# ── 안전 기본값 ──────────────────────────────────────────────────────────────
#  • TRADE_ENV = env/trade.env → 기본 TRADE_MODE=shadow(관측·주문 0). 라이브 전환은 operator 가
#    env 에서 KIS_ENV=prod + ENABLE_TRADING=true + CONFIRM_LIVE_TRADING=YES_I_UNDERSTAND 로만 연다.
#  • 이 스크립트는 ENABLE_TRADING 을 **건드리지 않는다**(주문 개방 = env 의 operator 결정).
#  • 러너는 내부 KST 연속세션 게이트(09:00–15:20)로 진입을 self-gate 한다 → 장외엔 관리만.
#  • env 비밀값을 출력/로깅하지 않는다 — 파일 **경로**만 인자로 전달.
#
# ── 관리 대상 ────────────────────────────────────────────────────────────────
#  trade 러너(단일). 로그인 자동 시동(launchd com.stockbot.v3.boot)은 대표님 지시로
#  2026-08-03 해제됨(plist → .disabled) — 러너 기동 경로 = 데스크 ON 토글(/api/control/bot) 또는
#  이 스크립트 수동 실행뿐. 수동 start/stop/force 는 그대로 이 스크립트.
#
# 사용:
#   bash scripts/restart_bot.sh [start]      # 데몬 시작(기본)
#   bash scripts/restart_bot.sh --force      # 기존 종료 후 재시작
#   bash scripts/restart_bot.sh --stop                # 런처 기동분 전체 종료
#   bash scripts/restart_bot.sh stop trade_runner     # 그 데몬만 종료(데스크 자동매매 OFF 가 사용)
#   bash scripts/restart_bot.sh --status
#   bash scripts/restart_bot.sh scan [premarket|intraday|measurement]  # on-demand 수동 스캔
#
set -euo pipefail

# Repo root = parent of scripts/ (portable; no hard-coded machine path).
ROOT="$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)"
PY="$ROOT/.venv/bin/python"
# Prefer cross-platform Python launcher when available (Windows · macOS · Linux SSOT).
if [ -x "$PY" ] && [ -f "$ROOT/scripts/restart_bot.py" ]; then
  exec "$PY" "$ROOT/scripts/restart_bot.py" "$@"
fi
DISCORD_ENV="${DISCORD_ENV:-$ROOT/env/discord.env}"
TRADE_ENV="${TRADE_ENV:-$ROOT/env/trade.env}"
RUN_DIR="$ROOT/.run"
LOG_DIR="$ROOT/logs"

# 상주 데몬 정의: "name|module|env-file|extra args". 매매 모드는 이제 env TRADE_MODE 가 결정한다
# (구 MODE=shadow|paper 프로세스 스위치 폐기 — shadow|live 한 러너 내부 게이트).
# 대표님 2026-09-16: discord 표면 폐기(운영 표면 = 대시보드 + 텔레그램). 기동 목록에서 뺀다.
# 이름으로 지정하면(`start discord_bot`) 아직 뜬다 — ALL_NAMES 에 남겨 둔 이유(되돌리기·정리용).
DAEMONS=(
  "trade_runner|stockbot.app.runner|$TRADE_ENV|"
)

# status / sweep 가 참조하는 고정 전체 집합.
ALL_NAMES="discord_bot trade_runner"
ALL_MODULES="stockbot.surface.discord.main stockbot.app.runner"

# ── 헬퍼 ─────────────────────────────────────────────────────────────────────
_field()  { echo "$1" | cut -d'|' -f"$2"; }
pidfile() { echo "$RUN_DIR/$1.pid"; }

_module_for_name() {  # daemon name → ps command 식별 토큰(미상이면 빈 문자열)
  case "$1" in
    discord_bot)   echo "stockbot.surface.discord.main" ;;
    trade_runner)  echo "stockbot.app.runner" ;;
    *)             echo "" ;;
  esac
}

# pid 가 살아있고 + 정말 이 모듈 프로세스인가(PID 재사용/탈취 방어). 모듈 미상이면 생사만 확인.
_pid_ours() {
  local pid="$1" module="$2"
  [ -n "$pid" ] || return 1
  kill -0 "$pid" 2>/dev/null || return 1
  [ -n "$module" ] || return 0
  ps -p "$pid" -o command= 2>/dev/null | grep -q -- "$module"
}

is_running() {  # name → 0 if alive AND 실제 해당 모듈(stale PID 재사용 제외)
  local pf pid
  pf="$(pidfile "$1")"
  [ -f "$pf" ] || return 1
  pid="$(cat "$pf" 2>/dev/null || true)"
  _pid_ours "$pid" "$(_module_for_name "$1")"
}

start_one() {
  local spec name module env extra pid
  spec="$1"
  name="$(_field "$spec" 1)"
  module="$(_field "$spec" 2)"
  env="$(_field "$spec" 3)"
  extra="$(_field "$spec" 4)"
  if is_running "$name"; then
    echo "ℹ️  이미 가동 중: $name (PID=$(cat "$(pidfile "$name")"))"
    return 0
  fi
  if [ ! -x "$PY" ]; then
    echo "❌ python 없음: $PY ($name 건너뜀)"
    return 0
  fi
  if [ ! -f "$env" ]; then
    echo "❌ env 파일 없음: $env ($name 건너뜀)"
    return 0
  fi
  # 중복기동 방어: PID 파일이 유실됐어도 동일(모듈+env) 프로세스가 살아있으면 spawn 거부.
  # 이중 러너 = KIS rate-limit 합산·상태충돌·이중주문 위험.
  if pgrep -f -- "$module --env-file $env" >/dev/null 2>&1; then
    echo "ℹ️  이미 실행 중(PID 파일 외): $name — spawn 거부(중복 방지). 종료는 --stop / sweep."
    return 0
  fi
  cd "$ROOT"
  # 로그 무한증가 방어: 10MB 초과 시 .prev 로 1세대 로테이션(macOS stat).
  local logf="$LOG_DIR/$name.log" sz
  if [ -f "$logf" ]; then
    sz="$(stat -f%z "$logf" 2>/dev/null || echo 0)"
    [ "$sz" -gt 10485760 ] 2>/dev/null && mv -f "$logf" "$logf.prev"
  fi
  # shellcheck disable=SC2086  # $extra 는 의도적 단어분리(다중 인자)
  nohup "$PY" -m "$module" --env-file "$env" $extra >>"$logf" 2>&1 &
  pid=$!
  echo "$pid" > "$(pidfile "$name")"
  # 즉사 감지(Codex 검수 HIGH-1, 2026-07-20): nohup 직후 무조건 "✅ 시작"을 찍으면 **부팅 가드 실패·
  # import 에러로 1초 만에 죽은 프로세스도 성공으로 보고**된다(재가동 시 조용한 실패). 짧게 기다렸다
  # 생존을 확인하고, 죽었으면 로그 꼬리와 함께 실패(non-zero)로 알린다. 부팅 가드/import 실패는
  # env 로드 직후라 즉시 발생하므로 2초면 감지된다(정상 부팅은 이 창을 넘겨 계속 산다).
  sleep 2
  if ! kill -0 "$pid" 2>/dev/null; then
    echo "❌ 시작 실패(즉시 종료): $name  PID=$pid"
    echo "   ── $logf 마지막 20줄 ──"
    tail -n 20 "$logf" 2>/dev/null | sed 's/^/   /'
    rm -f "$(pidfile "$name")"
    return 1
  fi
  echo "✅ 시작: $name  PID=$pid  로그: $LOG_DIR/$name.log"
}

_terminate() {  # name pid [module] → graceful SIGINT, 그래도 살아있으면 SIGKILL
  local name="$1" pid="$2" module="${3:-}" i
  [ -n "$module" ] || module="$(_module_for_name "$name")"
  [ -n "$pid" ] || { echo "  ℹ️  $name: PID 비어있음"; return 0; }
  if ! _pid_ours "$pid" "$module"; then
    echo "  ℹ️  $name: 미실행 또는 PID 재사용 — 시그널 보내지 않음"
    return 0
  fi
  echo "  → $name (PID=$pid) SIGINT(graceful)…"
  kill -INT "$pid" 2>/dev/null || true
  for i in 1 2 3 4 5 6 7 8 9 10; do
    kill -0 "$pid" 2>/dev/null || { echo "  ✅ $name 정상 종료"; return 0; }
    sleep 1
  done
  echo "  ⚠️ $name SIGINT 무시 — SIGKILL 강제"
  kill -KILL "$pid" 2>/dev/null || true
}

sweep_orphans() {  # 명시 호출 전용 — PID 파일과 무관하게 시스템 전역의 동일-모듈 프로세스 종료
  echo "🧹 SWEEP: 시스템 전역에서 v3 데몬 모듈 프로세스를 검색·종료"
  echo "   ⚠️ 이 런처가 안 띄운 프로세스(무인 launchd·별도 attended 세션)도 종료됩니다."
  local module pid pids any=0
  for module in $ALL_MODULES; do
    pids="$(pgrep -f -- "$module" 2>/dev/null || true)"
    for pid in $pids; do
      any=1
      echo "  발견: $module (PID=$pid)"
      _terminate "sweep:$module" "$pid" "$module"
    done
  done
  [ "$any" = "1" ] || echo "  (잔여 없음)"
  echo "✅ sweep 완료"
}

start_all() {
  echo "🚀 STOCKBOT V3 시작 — 단일 trade 러너(env TRADE_MODE)·in-process 스캔  trade env=$(basename "$TRADE_ENV")"
  local spec
  for spec in "${DAEMONS[@]}"; do
    start_one "$spec"
  done
  echo
  echo "  ▶ 스캔은 러너 in-process 스케줄러가 KST 06:30/08:00 장전(개장−50분 예산)·09:06/10:00/11:30 장중·16:10 측정으로 자동."
  echo "  상태: bash $0 --status"
  echo "  로그: tail -f $LOG_DIR/trade_runner.log"
  echo "  ⏰ 진입은 KST 09:00–15:20 연속세션(내부 게이트)·라이브는 env 3-게이트 필요. 장외엔 관리만."
  echo "  종료: bash $0 --stop"
  echo "  라이브 전환: env/trade.env 에서 KIS_ENV=prod + ENABLE_TRADING=true + CONFIRM_LIVE_TRADING=YES_I_UNDERSTAND (이 스크립트가 키를 못 바꿈)."
}

stop_one() {  # name → 그 데몬만 종료(PID 원장 대상). 다른 데몬은 시그널조차 받지 않는다.
  local name="$1" pf pid
  case " $ALL_NAMES " in
    *" $name "*) ;;
    *) echo "❌ 알 수 없는 데몬: $name  (대상: $ALL_NAMES)"; exit 2 ;;
  esac
  echo "🛑 $name 종료 중...(런처 PID 원장 대상 — 다른 데몬 무접촉)"
  pf="$(pidfile "$name")"
  if [ ! -f "$pf" ]; then
    echo "ℹ️  $name: PID 파일 없음(이미 정지했거나 런처 밖에서 기동). 잔여는 'sweep' 확인."
    echo "✅ 종료 완료"
    return 0
  fi
  pid="$(cat "$pf" 2>/dev/null || true)"
  _terminate "$name" "$pid"
  rm -f "$pf"
  echo "✅ 종료 완료"
}

stop_all() {
  echo "🛑 봇 종료 중...(런처가 띄운 PID 파일 대상만 — 무관 프로세스 보호)"
  shopt -s nullglob 2>/dev/null || true
  local pf name pid found=0
  for pf in "$RUN_DIR"/*.pid; do
    [ -e "$pf" ] || continue
    found=1
    name="$(basename "$pf" .pid)"
    pid="$(cat "$pf" 2>/dev/null || true)"
    _terminate "$name" "$pid"
    rm -f "$pf"
  done
  [ "$found" = "1" ] || echo "ℹ️  런처 PID 파일 없음. PID 파일 외 잔여는 'sweep'으로(주의: 전역 동일-모듈 살상)."
  echo "✅ 종료 완료"
}

status() {
  echo "📊 STOCKBOT V3 봇 상태"
  local name pf
  for name in $ALL_NAMES; do
    pf="$(pidfile "$name")"
    if is_running "$name"; then
      echo "  ✅ $name  PID=$(cat "$pf")  RUNNING"
    else
      echo "  ⬜ $name  STOPPED"
    fi
  done
}

run_scan() {  # on-demand 수동 스캔 — one-shot(foreground). 스케줄 스캔은 러너 in-process 가 담당.
  local mode="${1:-premarket}"
  cd "$ROOT"
  case "$mode" in
    premarket|PREMARKET)
      echo "🔍 장전 스캔 (PREMARKET) — 후보 생성…"
      "$PY" -m stockbot.app.scan.scan_runner --env-file "$TRADE_ENV" --scan-mode PREMARKET --log-json ;;
    intraday|intraday_hot)
      echo "🔍 장중 스캔 (intraday_hot)…"
      "$PY" -m stockbot.app.scan.scan_runner --env-file "$TRADE_ENV" --profile intraday_hot --log-json ;;
    measurement|eod|EOD)
      echo "🔍 EOD 측정 스캔…"
      "$PY" -m stockbot.app.scan.scan_runner --env-file "$TRADE_ENV" --measurement ;;
    *)
      echo "❌ 알 수 없는 스캔 모드: $mode  (premarket | intraday | measurement)"
      exit 2 ;;
  esac
}

usage() {
  cat <<EOF
STOCKBOT V3 봇 런처 (S4-6c2 단일 러너)
  실행 하나로: discord 봇 + trade 러너(스캔 in-process·자동 06:30/08:00 장전→09:00 매매).

  bash scripts/restart_bot.sh [start]     데몬 시작(기본)
  bash scripts/restart_bot.sh --force     기존 종료 후 재시작
  bash scripts/restart_bot.sh restart     동일
  bash scripts/restart_bot.sh --stop      런처 기동분 **전체** 종료(SIGINT→SIGKILL, PID 파일 대상)
  bash scripts/restart_bot.sh stop NAME   그 데몬만 종료(discord_bot | trade_runner) — 나머지 무접촉
  bash scripts/restart_bot.sh sweep       ⚠️ 전역 동일-모듈 강제정리(PID 파일 외·무인 세션 포함)
  bash scripts/restart_bot.sh --status    상태 조회
  bash scripts/restart_bot.sh scan MODE   on-demand 수동 스캔(premarket|intraday|measurement)

환경변수:
  TRADE_ENV=...   trade env(기본 env/trade.env). 매매 모드 = env TRADE_MODE(shadow|live).
  DISCORD_ENV=... discord env(기본 env/discord.env·무키 표면).

주의:
  • 기본 TRADE_MODE=shadow = 실시세로 would_trigger 반사실 기록, 주문/체결 없음.
  • 라이브 = env/trade.env: KIS_ENV=prod + ENABLE_TRADING=true + CONFIRM_LIVE_TRADING=YES_I_UNDERSTAND.
  • 평가/진입은 KST 09:00–15:20 연속세션 기준.
EOF
}

# ── 디스패치 ─────────────────────────────────────────────────────────────────
mkdir -p "$RUN_DIR" "$LOG_DIR"
cmd="${1:-start}"
case "$cmd" in
  start|--start)     start_all ;;
  --force|force)     stop_all; echo; start_all ;;
  restart|--restart) stop_all; echo; start_all ;;
  stop|--stop)       shift || true
                     if [ -n "${1:-}" ]; then stop_one "$1"; else stop_all; fi ;;
  sweep|--sweep)     sweep_orphans ;;
  status|--status)   status ;;
  scan)              shift || true; run_scan "${1:-premarket}" ;;
  help|--help|-h)    usage ;;
  *) echo "❌ 알 수 없는 명령: $cmd"; echo; usage; exit 2 ;;
esac
