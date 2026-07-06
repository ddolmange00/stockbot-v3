#!/usr/bin/env bash
#
# STOCKBOT V3 봇 런처 — start / stop / status / force / restart / scan
# (CRYPTO_PROJECT/scripts/restart_bot.sh 의 UX 모델: PID 추적·SIGKILL 강제·상태 조회)
#
# ── 안전 기본값 ──────────────────────────────────────────────────────────────
#  • TRADER_ENV = env/trader.paper.env → KIS **모의(shadow)** 매매. 라이브는
#    operator 가 env 파일을 교체 + ENABLE_TRADING 플립으로만 연다(구조 불변).
#  • 이 스크립트는 ENABLE_TRADING 을 **건드리지 않는다**(주문 개방 = env 의 operator 결정).
#  • order_loop 은 내부 KST 연속세션 게이트(09:00–15:20)로 진입을 self-gate 한다
#    → 장외엔 포지션 관리만, 신규 진입 0. 별도 시간 cron 불필요.
#  • env 비밀값을 출력/로깅하지 않는다 — 파일 **경로**만 인자로 전달.
#
# ── 관리 대상 ────────────────────────────────────────────────────────────────
#  기본(대표님 요청): discord 봇 + 트레이더 매매 루프(order_loop).
#  observe 루프는 KIS 폴 부담(quote-split 의존)으로 기본 제외 — INCLUDE_OBSERVE=1 로 추가.
#  후보 생성 스캔(scan_runner)은 `scan` 서브커맨드로 별도 실행(장전/장중/EOD).
#  재부팅(로그인) 자동 시동 = launchd com.stockbot.v3.boot(RunAtLoad 1회·KeepAlive 없음 —
#  scripts/launchd/com.stockbot.v3.boot.plist·2026-07-06). 수동 start/stop/force 는 그대로 이 스크립트.
#
# 사용:
#   bash scripts/restart_bot.sh [start]      # 데몬 시작(기본)
#   bash scripts/restart_bot.sh --force      # 기존 종료 후 재시작
#   bash scripts/restart_bot.sh --stop
#   bash scripts/restart_bot.sh --status
#   bash scripts/restart_bot.sh scan [premarket|intraday|measurement]
#
set -euo pipefail

ROOT="/Users/ljm/STOCKBOT_V3"
SELF="$ROOT/scripts/restart_bot.sh"   # 스케줄러 self 재기동용 절대경로(cd 후 $0 상대경로 깨짐 방지)
PY="$ROOT/.venv/bin/python"
DISCORD_ENV="${DISCORD_ENV:-$ROOT/env/discord.env}"
TRADER_ENV="${TRADER_ENV:-$ROOT/env/trader.paper.env}"
RUN_DIR="$ROOT/.run"
LOG_DIR="$ROOT/logs"

ORDER_INTERVAL="${ORDER_INTERVAL:-5}"
OBSERVE_INTERVAL="${OBSERVE_INTERVAL:-2}"

# 매매 모드:
#   shadow(기본) = observe_loop. 실시세로 would_trigger 반사실 기록. 주문/체결 없음(가짜 호가창 회피).
#                  ENABLE_TRADING 불필요. 실거래 환경에 충실(진입-측 shadow).
#   paper        = order_loop. KIS 모의계좌에 실제 제출(모의 호가창=가짜 체결). ENABLE_TRADING=true 필요.
MODE="${MODE:-shadow}"

# 상주 데몬 정의: "name|module|env-file|extra args"
DAEMONS=("discord_bot|v3_discord.main|$DISCORD_ENV|--log-json")
case "$MODE" in
  shadow)
    DAEMONS+=("trader_observe|engine.orchestration.runtime.observe_loop|$TRADER_ENV|--interval $OBSERVE_INTERVAL --log-json")
    ;;
  paper)
    DAEMONS+=("trader_order|engine.orchestration.runtime.order_loop|$TRADER_ENV|--interval $ORDER_INTERVAL --log-json")
    ;;
  *)
    echo "❌ MODE=$MODE 알 수 없음 (shadow | paper)"; exit 2 ;;
esac

# status / sweep 가 참조하는 고정 전체 집합(시작 시 옵션과 무관하게 정리·조회).
ALL_NAMES="discord_bot trader_order trader_observe scheduler"
ALL_MODULES="v3_discord.main engine.orchestration.runtime.order_loop engine.orchestration.runtime.observe_loop"

# KST 자동 스캔 슬롯: "marker_key|scan_mode|start_HHMM|expiry_HHMM".
# 윈도우 = [start, expiry]. 윈도우 안에서만 실행, 지나간 슬롯은 backlog 일괄실행 않고 skip-마킹.
#   premarket = 그날 base 워치리스트 → 세션 내내 catch-up 유효(0830–1520).
#   intraday  = 모멘텀 refresh → 짧은 윈도우(다음 슬롯/마감까지)라 늦으면 skip.
#   orb0906   = S01(2026-07-03): 5분 오프닝 레인지 확정(09:05) 직후 ORB 후보 생성 —
#               첫 장중 스캔이 10:00 이면 09:05~10:00 돌파(ORB 황금 구간)를 통째로 놓침.
#   measurement = EOD 측정(매매 무관).
SCAN_SLOTS=(
  "premarket|premarket|0830|1520"
  "orb0906|intraday|0906|1000"
  "intraday1|intraday|1000|1130"
  "intraday2|intraday|1130|1520"
  "measurement|measurement|1610|2359"
)

# ── 헬퍼 ─────────────────────────────────────────────────────────────────────
_field()  { echo "$1" | cut -d'|' -f"$2"; }
pidfile() { echo "$RUN_DIR/$1.pid"; }

_module_for_name() {  # daemon name → ps command 식별 토큰(미상이면 빈 문자열)
  case "$1" in
    discord_bot)    echo "v3_discord.main" ;;
    trader_order)   echo "engine.orchestration.runtime.order_loop" ;;
    trader_observe) echo "engine.orchestration.runtime.observe_loop" ;;
    scheduler)      echo "__scheduler" ;;
    *)              echo "" ;;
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
  # 이중 order_loop = KIS rate-limit 합산·상태충돌·이중주문 위험.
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
  if [ "$MODE" = "shadow" ]; then
    echo "🚀 STOCKBOT V3 시작 — MODE=shadow (observe·실시세·would_trigger 기록·주문 없음)"
  else
    echo "🚀 STOCKBOT V3 시작 — MODE=paper ⚠️ (order_loop·KIS 모의계좌 실제 제출)  trader env=$(basename "$TRADER_ENV")"
  fi
  local spec
  for spec in "${DAEMONS[@]}"; do
    start_one "$spec"
  done
  start_scheduler   # KST 자동 스캔(08:30 장전·장중·EOD) — catch-up 내장
  echo
  echo "  ▶ 흐름: (자동) 08:30 장전 스캔 → 09:00 평가 시작. 8:30 이후 켜면 즉시 스캔 후 평가."
  echo "  상태: bash $0 --status"
  if [ "$MODE" = "shadow" ]; then
    echo "  로그: tail -f $LOG_DIR/trader_observe.log   /   tail -f $LOG_DIR/scheduler.log"
    echo "  ⏰ shadow: KST 09:00–15:20 실시세로 would_trigger(반사실) 기록 — 주문/체결 없음. 대시보드 dashboard.json."
  else
    echo "  로그: tail -f $LOG_DIR/trader_order.log   /   tail -f $LOG_DIR/scheduler.log"
    echo "  ⏰ paper: 진입은 KST 09:00–15:20 연속세션에만(내부 게이트)·ENABLE_TRADING=true 필요. 장외엔 포지션 관리만."
  fi
  echo "  종료: bash $0 --stop"
  echo "  paper 전환: MODE=paper bash $0 --force   (KIS 모의 제출·env ENABLE_TRADING=true 선결)"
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

run_scan() {  # 후보 생성/측정 — one-shot(foreground, 완료까지 블록)
  local mode="${1:-premarket}"
  cd "$ROOT"
  case "$mode" in
    premarket|PREMARKET)
      echo "🔍 장전 스캔 (PREMARKET) — 후보 생성…"
      "$PY" -m v3_discord.scan_runner --env-file "$DISCORD_ENV" --scan-mode PREMARKET --log-json ;;
    intraday|intraday_hot)
      echo "🔍 장중 스캔 (intraday_hot)…"
      "$PY" -m v3_discord.scan_runner --env-file "$DISCORD_ENV" --profile intraday_hot --log-json ;;
    measurement|eod|EOD)
      echo "🔍 EOD 측정 스캔…"
      "$PY" -m v3_discord.scan_runner --env-file "$DISCORD_ENV" --measurement ;;
    *)
      echo "❌ 알 수 없는 스캔 모드: $mode  (premarket | intraday | measurement)"
      exit 2 ;;
  esac
}

# ── KST 자동 스캔 스케줄러 ───────────────────────────────────────────────────
# 한 슬롯을 평가: 오늘 미실행 + 현재 KST 시각이 목표를 지났으면 스캔 1회 실행.
# catch-up 내장: 늦게 켜도 지난 슬롯이 오늘 미실행이면 즉시 실행된다.
#   반환: 0 = 이번 호출에 스캔을 트리거함(스케줄러가 이번 분은 여기서 종료=분당 1스캔, 버스트 방지)
#         1 = 아무것도 안 함(아직 이름/이미 done/윈도우 경과) → 다음 슬롯 평가
maybe_scan() {
  local key="$1" mode="$2" start="$3" expiry="$4" today now_hm now s e donef tryf n
  today="$(TZ=Asia/Seoul date +%Y%m%d)"
  now_hm="$(TZ=Asia/Seoul date +%H%M)"
  now=$((10#$now_hm)); s=$((10#$start)); e=$((10#$expiry))   # 10# = 0830 octal 오해석 차단
  donef="$RUN_DIR/scan.$key.$today.done"
  tryf="$RUN_DIR/scan.$key.$today.try"
  [ -f "$donef" ] && return 1
  [ "$now" -lt "$s" ] && return 1                       # 아직 이름
  if [ "$now" -gt "$e" ]; then                          # 윈도우 경과 → backlog 일괄실행 차단
    : > "$donef"
    echo "$(date '+%F %T') ⏭ $key 윈도우 경과(${start}-${expiry}) — skip(밀린 스캔 일괄실행 안 함)" >> "$LOG_DIR/scheduler.log"
    return 1
  fi
  echo "$(date '+%F %T') 스캔 트리거: $key ($mode)" >> "$LOG_DIR/scheduler.log"
  if run_scan "$mode" >>"$LOG_DIR/scheduler.log" 2>&1; then
    : > "$donef"
    rm -f "$tryf"
    echo "$(date '+%F %T') ✅ $key 완료 → 워치리스트(후보) 갱신·order_loop reloader 자동 픽업" >> "$LOG_DIR/scheduler.log"
  else
    n="$(cat "$tryf" 2>/dev/null || echo 0)"; n=$((n + 1)); echo "$n" > "$tryf"
    echo "$(date '+%F %T') ⚠️ $key 스캔 실패 (시도 $n/3)" >> "$LOG_DIR/scheduler.log"
    if [ "$n" -ge 3 ]; then
      : > "$donef"
      echo "$(date '+%F %T') ⛔ $key 3회 실패 — 오늘 포기(수동 점검: bash $SELF scan $mode)" >> "$LOG_DIR/scheduler.log"
    fi
  fi
  return 0
}

# 지난 날짜 마커만 정리. 오늘 마커는 보존 = **봇 재시작 시 동일 슬롯 재스캔 방지의 핵심**
# (마커는 디스크 영속이라 stop→start/크래시 재기동에도 오늘 done 슬롯은 다시 안 돈다).
_cleanup_old_markers() {
  local today f base datepart
  today="$(TZ=Asia/Seoul date +%Y%m%d)"
  shopt -s nullglob 2>/dev/null || true
  for f in "$RUN_DIR"/scan.*.done "$RUN_DIR"/scan.*.try; do
    [ -e "$f" ] || continue
    base="$(basename "$f")"
    datepart="$(echo "$base" | sed -E 's/^scan\.[^.]*\.([0-9]{8})\..*$/\1/')"
    [ "$datepart" = "$today" ] || rm -f "$f"
  done
}

# 백그라운드 상주: 1분마다 평일 슬롯 평가. 주말 skip. (KRX 공휴일은 scan_runner/order_loop
# 내부 KIS 캘린더가 처리 — 공휴일 스캔은 후보 0·진입 0으로 무해.)
scheduler_loop() {
  _cleanup_old_markers   # 지난 날짜 마커만 청소(오늘 done 마커 보존 → 재시작 중복스캔 방지)
  echo "$(date '+%F %T') scheduler 시작 (KST 자동 스캔: 08:30/10:00/11:30/16:10)" >> "$LOG_DIR/scheduler.log"
  while true; do
    local dow slot key mode s e
    dow="$(TZ=Asia/Seoul date +%u)"   # 1=월 … 7=일
    if [ "$dow" -le 5 ]; then
      for slot in "${SCAN_SLOTS[@]}"; do
        key="$(_field "$slot" 1)"; mode="$(_field "$slot" 2)"
        s="$(_field "$slot" 3)"; e="$(_field "$slot" 4)"
        # 트리거되면 break = 이번 분엔 1스캔만(여러 due 슬롯이 한꺼번에 폭주하지 않게).
        if maybe_scan "$key" "$mode" "$s" "$e"; then
          break
        fi
      done
    fi
    sleep 60
  done
}

start_scheduler() {
  if is_running "scheduler"; then
    echo "ℹ️  이미 가동 중: scheduler (PID=$(cat "$(pidfile scheduler)"))"
    return 0
  fi
  if pgrep -f -- "__scheduler" >/dev/null 2>&1; then
    echo "ℹ️  scheduler 이미 실행 중(PID 파일 외) — spawn 거부"
    return 0
  fi
  cd "$ROOT"
  nohup bash "$SELF" __scheduler >>"$LOG_DIR/scheduler.log" 2>&1 &
  echo $! > "$(pidfile scheduler)"
  echo "✅ 시작: scheduler  PID=$!  (KST 08:30 장전·10:00/11:30 장중·16:10 측정 자동)"
}

usage() {
  cat <<EOF
STOCKBOT V3 봇 런처
  실행 하나로: 자동 08:30 장전 스캔 → 09:00 매매. 늦게 켜면 스캔여부 확인 후 즉시 스캔→매매.

  bash scripts/restart_bot.sh [start]     데몬 + 자동 스캔 스케줄러 시작(기본)
  bash scripts/restart_bot.sh --force     기존 종료 후 재시작
  bash scripts/restart_bot.sh restart     동일
  bash scripts/restart_bot.sh --stop      런처 기동분 종료(SIGINT→SIGKILL, PID 파일 대상)
  bash scripts/restart_bot.sh sweep       ⚠️ 전역 동일-모듈 강제정리(PID 파일 외·무인 세션 포함)
  bash scripts/restart_bot.sh --status    상태 조회
  bash scripts/restart_bot.sh scan MODE   스캔 1회(premarket|intraday|measurement)

환경변수:
  MODE=shadow|paper    매매 모드. 기본 shadow(observe·실시세·주문X·가짜 호가창 회피).
                       paper=order_loop(KIS 모의 제출·ENABLE_TRADING=true 필요).
  TRADER_ENV=...        trader env(기본 env/trader.paper.env)
  ORDER_INTERVAL=5      order_loop tick 초 (paper)
  OBSERVE_INTERVAL=2    observe tick 초 (shadow)

주의:
  • shadow(기본) = 실시세로 would_trigger 반사실 기록, 주문/체결 없음 → 실거래 환경에 충실.
  • paper 전환 = MODE=paper + TRADER_ENV 의 ENABLE_TRADING=true (이 스크립트가 키를 못 바꿈).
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
  stop|--stop)       stop_all ;;
  sweep|--sweep)     sweep_orphans ;;
  status|--status)   status ;;
  scan)              shift || true; run_scan "${1:-premarket}" ;;
  __scheduler)       scheduler_loop ;;   # 내부 전용(start 가 nohup 으로 기동)
  help|--help|-h)    usage ;;
  *) echo "❌ 알 수 없는 명령: $cmd"; echo; usage; exit 2 ;;
esac
