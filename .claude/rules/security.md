# 보안·Env 원칙 (상세)

## Env 로딩 규칙

- `load_dotenv()` 기본 탐색 절대 금지
- 반드시 `load_env(explicit_path)` 명시 경로만 사용
- 한 프로세스에는 한 종류의 KIS 키만 주입
- paper/prod 키를 같은 프로세스에 동시에 넣지 않음

## v3_discord Boot Guard

다음 중 하나라도 감지되면 부팅 실패:
- KIS_APP_KEY 존재
- KIS_APP_SECRET 존재
- KIS_ACCOUNT_NO 존재
- ENABLE_TRADING=true

구현 위치: `v3_discord/main.py` 최상단, 다른 모듈 import 이전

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

파일 저장: 반드시 atomic write (write_json from common/utils/atomic_json.py)
