# 자료조사 — signals/event (← scanner/news_velocity)

> Stage 3. 뉴스 velocity 1모듈을 engine/signals/event로 이동.

## 대상
`news_velocity.py`(66줄): 뉴스 velocity soft 신호 — 순수 로직(scanner import 0·자기완결).

## 분석 (relocation)
- 단발 뉴스 빈도/velocity → soft 신호. 임계 = measure-gate 동결(원칙 G). byte-identical.
- 검수: div0(velocity 분모·시간창)·None(빈 뉴스). 작은 순수 모듈이라 표면 작음.

## 이동 충격
- 소비처 ~4: engine/discovery/providers/naver_news(이동완료·engine→engine) + scanner/signal_enrichment/news(미이동·과도기)
  + 테스트(test_news_velocity·test_scan_runner).
- 재배선: `v3_discord.scanner.news_velocity` → `engine.signals.event.news_velocity`.
