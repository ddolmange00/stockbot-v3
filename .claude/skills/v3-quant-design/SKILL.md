---
name: v3-quant-design
description: STOCKBOT V3의 스캔·전략·진입·측정 로직을 설계할 때 데이터 정직성, look-ahead, 비용, 표본, runtime 관통을 강제한다.
---

# V3 퀀트 설계 규율

## 적용 범위

- `stockbot/market_data`, `stockbot/structure`, `stockbot/strategies`, `stockbot/scenario`, `stockbot/entry`, `stockbot/risk`, `stockbot/learning`
- `stockbot/shared/quant`
- `STRATEGY.md` 해당 절과 대응 패키지 `README.md`

US 작업은 같은 원칙을 `stockbot/markets/us`와 `us_*` 모듈에 적용하되 `PLAN.md` 슬라이스 순서를 앞당기지 않는다.

## 불변식

1. **hard/soft 분리:** 거래 불가·손상·안전 위반만 hard block. 매력도는 점수·태그·상대순위다.
2. **data honest:** 부재·불충분·비유한 입력은 None/omit/unknown으로 남긴다. 0으로 날조하지 않는다.
3. **look-ahead 0:** 판단 시점 이후 봉·고가·체결·공시를 과거 feature에 넣지 않는다.
4. **provenance:** as-of, source, trading date, completed-bar/watermark가 decision과 trade event까지 이어진다.
5. **net 성과:** 세금·수수료·슬리피지·갭·부분체결을 포함한다.
6. **표본 정직성:** 작은 n, 날짜/종목/레짐 집중, 음의 스큐와 tail loss를 숨기지 않는다.
7. **기준 사전 고정:** 최소 표본·관측기간·expectancy·MDD·연속손실 기준을 결과 전에 고정한다.
8. **runtime 관통:** detector나 registry 존재만으로 완료 처리하지 않는다. scenario → trigger → risk → shadow
   manage/exit → ledger/measurement 소비를 확인한다.
9. **LLM 권한 제한:** 설명·보조 해석만 허용하고 BUY/SELL·risk override 권한을 주지 않는다.
10. **Shadow 우선:** Shadow 단계에서 실주문 능력이나 Discord 확장을 함께 끌어오지 않는다.

## 설계 산출물

- 입력과 as-of
- hard/soft 판정
- 경우의 수 분기표
- producer → consumer → runtime 경로
- 실패·부재·stale 처리
- 측정 계약과 승격 기준
- 테스트·평일 probe·운영 검증
- 소유 `PLAN.md` ID와 `plan/<주제>.md` 절

기존 V2·구 `flow/`·삭제 경로는 아이디어 참고만 가능하며 현재 코드에 재현됐는지 직접 확인한다.
