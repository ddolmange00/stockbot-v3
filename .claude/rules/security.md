# 보안·Env 원칙 (상세)

## Env 로딩 규칙

- `load_dotenv()` 기본 탐색 절대 금지
- 반드시 `load_env(explicit_path)` 명시 경로만 사용
- 한 프로세스에는 한 종류의 KIS 키만 주입
- paper/prod 키를 같은 프로세스에 동시에 넣지 않음

> **P2-6 명시 예외(대표님 승인 2026-06-12, quote-split)**: v3_trader 프로세스(observe/order)는
> 주(paper) 키에 **더해** `KIS_QUOTE_*` 네임스페이스의 **계좌 없는 시세 전용** 2번째 앱키(보통
> 남는 실계좌 prod 앱키)를 가질 수 있다 — 단일 앱키 rate-limit 합산 해소 목적. 규칙의 의도
> (paper/prod 오거래 방지)는 구조로 보존된다: ①quote 키는 `KisQuoteOnlyConfig`로만 빌드되며
> 이 dataclass엔 **계좌 필드 자체가 없음**(잔고·주문 구조적 불가, order client 생성 불가)
> ②주문 경로(`KisOrderClient`)는 여전히 주 paper 키/계좌만 사용 ③`KIS_QUOTE_*`는 `KIS_*`와
> 분리된 네임스페이스라 TraderEnvGuard의 주-키 env/URL 정합 검사와 무간섭 ④quote 네임스페이스에
> 계좌 변수가 절반-설정되면 config 빌더가 fail-closed. 이 예외는 **시세 read 전용 분리**에만
> 적용되며, 두 개의 "거래 가능" 키 동시 주입은 여전히 절대 금지.

## v3_discord Boot Guard

**Phase 1-B 완화(2026-05-31):** 스캐너가 라이브 KR 시세를 받으려면 **읽기 전용 KIS 앱키**가 필요하다. 따라서 `KIS_APP_KEY`/`KIS_APP_SECRET`은 **허용**으로 변경. 거래 능력을 여는 것만 hard-block 유지:

부팅 실패(hard-block):
- **KIS_ACCOUNT_NO 존재** ← 구조적 방화벽. CANO는 inquire-balance·order-cash의 필수값이라, CANO 미주입 앱키는 주문·잔고 조회가 **구조적으로 불가**.
- ENABLE_TRADING=true

허용:
- KIS_APP_KEY / KIS_APP_SECRET (시세 전용)
- DART / BOK / Naver 등 분석 키 (애초에 KIS-scope 아님)

근거: 스캐너 데이터 소스 = 남는 실계좌 앱키(0원·**계좌번호 미주입**). 주문은 계좌가 없어 불가, 0원은 2차 백스톱. ⚠️ **실(prod) 앱키가 약한 프로세스에 있으므로 discord env 0600 + 키 절대 로깅 금지 필수**(유출시 prod 시세조회 가능, 주문 불가).

구현 위치: `v3_discord/main.py` 최상단, 다른 모듈 import 이전. 강제: `tests/unit/test_env_loader.py::TestDiscordEnvGuard`.

## v3_trader Boot Guard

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

v3_discord → v3_trader 전달 파일 = "오늘 감시할 후보 계약서" (매수 신호 아님)

금지 필드: action / buy / sell / order_side / trade_eligible / entry_signal / buy_signal
허용: symbol / rank / scores / key_levels / allowed_playbooks / activation_required / risk_flags

파일 저장: 반드시 atomic write (write_json from engine/shared/utils/atomic_json.py)
