# V108 Live Integration Status

## 목적
V108은 별도 목업이 아니라 현재 정본 `desk.html`을 빌드 입력으로 삼는 실제 통합 후보입니다.
정본 `/desk`는 변경하지 않고 `/v108`에서 병행 검증합니다.

## 실제 코드 연결
- Windows shell: `desktop/stock_desk_windows.py` → 현재 정본 `/desk`
- API owner: `stockbot/surface/dashboard/app.py`
- V108 candidate route: `/v108`
- Candidate template: `templates/desk_v108_live.html`
- Market-map V2는 기존 `/v2` Svelte/deck.gl을 유지합니다.

## V108 소스 레이어
- `ui-prototypes/v108_theme.css`: 라이트·고밀도 시각 레이어
- `ui-prototypes/v108_runtime.js`: LIVE ribbon, GET endpoint inspector, scan 검색/3종목 비교
- `ui-prototypes/build_v108.py`: 매번 최신 canonical `desk.html`에서 V108 후보 재생성
- `ui-prototypes/v108_preview_proxy.py`: 9102 GET-only 실제 원장 preview

## 안전 경계
- V108 runtime에는 POST fetch가 없습니다.
- Preview의 모든 POST는 HTTP 405입니다.
- Bot/control/order/portfolio write 계약은 기존 서버가 계속 소유합니다.
- 기존 Lightweight Charts 캔들·거래량·크로스헤어·계획선 구현을 그대로 재사용합니다.

## 검증
- dashboard routes / atlas layout / process boundary 회귀 묶음 PASS
- `test_v108_candidate.py`: /v108 병행 route + /desk 무변경 PASS
- 실제 9101 durable API를 GET-only proxy로 소비하는 preview 200 확인
- Preview에서 `POST /api/control/bot` 405 확인

## 다음 컷오버 게이트
1. V108 실제 화면 데스크톱/모바일 시각 감사
2. Brief/Auto/Scan/Search의 live data parity
3. 계좌·포트폴리오·시스템 화면 회귀
4. operator POST UX는 reason/revision/2단확인 계약과 함께 별도 단계
5. 모든 게이트 통과 후에만 `/desk` template 컷오버
