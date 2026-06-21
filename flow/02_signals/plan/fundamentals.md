# 구현계획 — signals/fundamentals

> Stage 3. 3 펀더멘털 모듈 byte-identical 이동.

## 방식
1. `engine/signals/fundamentals/__init__.py` 신설 + `git mv` piotroski·sue_pead·dart_disclosure → engine/signals/fundamentals/.
2. import 재배선: `v3_discord.scanner.{piotroski,sue_pead,dart_disclosure}` → `engine.signals.fundamentals.{…}` (~10 소비처).
3. 로직 변경 0(F-Score 임계·SUE 파라미터·severity 표 동결).

## 검증
- pytest 4327 회귀 0 + ruff clean + import smoke. Codex 적대(이동 순수성 + lookahead/div0/None 배치).

## 완료 (Stage 3 · 커밋 예정)
- **이동**: 3모듈 `git mv` → engine/signals/fundamentals/(R100)+`__init__`. import 재배선 ~10 소비처. 로직 변경 0.
- **검증**: import smoke OK · pytest 4327 회귀 0 · ruff clean · manifest 무결성 OK.
- **Codex 적대검수**(gpt-5.5 xhigh): A)이동 순수 **clean**(R100·소비처 재배선·잔여 0). 3모듈 본체 clean(piotroski
  div0/결측 가드·DART unmatched→neutral·API err→None). 2건은 **인접 모듈**(이동 파일 무관) → §5b:
  - **E**(MEDIUM): `kis_fundamentals` 최신 annual EPS None이면 `continue`→prior year를 latest로 승격→SUE 신선도 오류.
  - **F**(MEDIUM-HIGH·risk): DART as_of=`latest_completed_date`(가격봉)→월요일 장전 스캔이 주말/장전 공시 누락
    =hard-risk(상폐/횡령) fail-open. ⚠️단 PIT 일관성 vs 신선도 = **설계결정**(owner).
- 검증(맹신 금지): 둘 다 Codex repro + 실코드 라인 확인. fundamentals 이동은 byte-identical이라 무관.
