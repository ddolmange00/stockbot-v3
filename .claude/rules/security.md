# 보안·Env 원칙 (상세)

## Env 로딩 규칙

- `load_dotenv()` 기본 탐색 절대 금지
- 반드시 `load_env(explicit_path)` 명시 경로만 사용
- 한 프로세스에는 한 종류의 KIS 키만 주입
- paper/prod 키를 같은 프로세스에 동시에 넣지 않음

> **P2-6 명시 예외(대표님 승인 2026-06-12, quote-split)**: trade 러너 프로세스(observe/order)는
> 주(paper) 키에 **더해** `KIS_QUOTE_*` 네임스페이스의 **계좌 없는 시세 전용** 2번째 앱키(보통
> 남는 실계좌 prod 앱키)를 가질 수 있다 — 단일 앱키 rate-limit 합산 해소 목적. 규칙의 의도
> (paper/prod 오거래 방지)는 구조로 보존된다: ①quote 키는 `KisQuoteOnlyConfig`로만 빌드되며
> 이 dataclass엔 **계좌 필드 자체가 없음**(잔고·주문 구조적 불가, order client 생성 불가)
> ②주문 경로(`KisOrderClient`)는 여전히 주 paper 키/계좌만 사용 ③`KIS_QUOTE_*`는 `KIS_*`와
> 분리된 네임스페이스라 TraderEnvGuard의 주-키 env/URL 정합 검사와 무간섭 ④quote 네임스페이스에
> 계좌 변수가 절반-설정되면 config 빌더가 fail-closed. 이 예외는 **시세 read 전용 분리**에만
> 적용되며, 두 개의 "거래 가능" 키 동시 주입은 여전히 절대 금지.

## Discord 표면 Boot Guard (S6-B 무키 강제 — 구 v3_discord Phase 1-B 완화 폐기)

**S6-B(2026-07-12): 표면 = 완전 무키.** 재설계 후 discord 봇은 trade 코어의 export 스냅샷·요청 마커만 소비한다 — 스캔·KIS 호출·주문 능력 전무. 라이브 스캔은 trade 러너 프로세스(env/trade.env)가 in-process로 수행하고, `/scan refresh`·`/watch_add`·`/watch_remove`는 요청 마커 파일만 남긴다.

부팅 실패(hard-block, `SurfaceEnvGuard`):
- **`KIS_` prefix 전 네임스페이스** (KIS_APP_KEY/SECRET·KIS_ACCOUNT_NO·KIS_QUOTE_*·KIS_ENV·KIS_BASE_URL 전부)
- ENABLE_TRADING=true

허용:
- DISCORD_*·OLLAMA_*·DART / BOK / Naver 등 비-KIS 분석 키

구 Phase 1-B "읽기전용 KIS 앱키 허용"(스캐너 in-process 시절)과 그 경로의 가드 `DiscordEnvGuard`는 **폐기(S7-W3)**. KIS 를 실사용하는 수동 도구(`trade/infra/scan_runner.py` CLI·`scripts/probe_kis_*`)는 `env/trade.env` + `TraderEnvGuard.check` 를 쓰고(D1: 스캐너-키 방화벽 폐지 — 주문 능력은 발주 게이트 4중 방어가 전담), 로컬/KRX 전용 도구(측정 러너·`scripts/run_eod_verdict.py`)는 무가드(로컬/KRX read-only).

구현 위치: `surface/discord/main.py` 부트 시퀀스. 강제: `tests/unit/test_env_loader.py::TestSurfaceEnvGuard`.

## trade 러너 Boot Guard (TraderEnvGuard — 구 v3_trader 명칭 승계)

- KIS_ENV는 반드시 "paper" 또는 "prod"
- KIS_ENV=prod + ENABLE_TRADING=true → CONFIRM_LIVE_TRADING=YES_I_UNDERSTAND 필수
- KIS_ENV와 KIS_BASE_URL 불일치 시 부팅 실패
- ENABLE_TRADING=false이면 실계좌 조회는 가능, 주문은 절대 금지

## 실거래 안전장치

ENABLE_TRADING=true AND CONFIRM_LIVE_TRADING=YES_I_UNDERSTAND 둘 다 없으면
주문 실행 코드 진입 절대 금지. 실전 거래는 Phase 6 이후만 검토.

## 비밀 출력 금지 (절대)

- .env 파일 내용
- KIS_APP_KEY / KIS_APP_SECRET / KIS_ACCOUNT_NO 값
- DISCORD_TOKEN / TELEGRAM_BOT_TOKEN 값
- API key / appsecret 일체

## 금지 명령어

```bash
rm -rf           # 절대 금지
git reset --hard # 절대 금지
git clean -fd    # 절대 금지
```

## Candidate 파일 계약

스캔 산출 candidate 파일 = "오늘 감시할 후보 계약서" (매수 신호 아님 — 표시·관측용.
진입 권위는 시나리오 큐 in-process[S4]이며, 이 파일은 dashboard/discord 표시와 측정이 소비)

금지 필드: action / buy / sell / order_side / trade_eligible / entry_signal / buy_signal
허용: symbol / rank / scores / key_levels / allowed_playbooks / activation_required / risk_flags

파일 저장: 반드시 atomic write (write_json from trade/shared/utils/atomic_json.py)
