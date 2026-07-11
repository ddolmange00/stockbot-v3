# S3 — 전략 결정핵 통일 (계약)

> research = [research.md](research.md) (판정 D3-1~D3-8). 해소 통점 = MASTER §0 (d)+(e상류) + owner 2단 라벨 지시.

1. **목표 결과**: ①모든 후보에 2단 라벨(scan_strategy 1차·entry_strategy 2차) 실재·표시 계약 포함 ②전략
   부착이 매트릭스 단일 SSOT(`trade/strategy/matrix.py`) lookup — 어댑터 하드코딩·registry emits·랭커 grant
   3계층 폐기 ③상위 N 후보 시나리오 non-None 보장(honest 트레일 예외 명시) ④regime canonical 단일화
   (market_regime — kospi_regime 폐기·conviction 재배선) ⑤Signal 계약(conviction+thesis+abstain·date-as-of)
   부착 어댑터 ⑥`PULLBACK_MOMENTUM_LEADER` 스캔 전략+디텍터+매트릭스 행(donsan 3-tier) 가동(shadow).
2. **검증**: 슬라이스별 pytest(분기표 전수·거동보존[매트릭스 교체 전후 playbook 부여 동등성 — 의도 변경분
   제외]·판정 동등성[regime]) + 전체 실패집합 ⊆ baseline + ruff + quant-reviewer 검수(SL2는 conviction 인접이라
   강도 상향). 눌림목 look-ahead(완료봉·급등일 이후만) 테스트 pin.
3. **제약**: trade-inert 원칙 유지 범위 명확화 — 매트릭스 교체는 **의도된 거동 변경**(vote-only 후보에
   playbook 부여 확대)이므로 변경 전/후 부여 diff를 테스트로 명시(무의식 변경 0). 실매매 게이트·kill_switch
   무접촉. order-path 파일은 SL2 conviction 재배선 1점만(최소 diff·판정 동등성 증명).
4. **경계**: 쓰기 = trade/strategy/*·engine/ranking/*·engine/signals/adapters(부착부만)·engine/strategy/
   strategy_spec.py·trade/shared/contracts/candidate_schema.py(2단 라벨 필드)·engine/entry/conviction.py
   (SL2 1점)·trade/observe/market_context(SL2)·tests/. 금지 = 발주·risk_engine·kill_switch·position.
5. **반복 전략**: SL1a(스키마+라벨 도출) → SL1b(매트릭스 교체)·SL2(regime) 병렬 → SL4(시나리오 보장) →
   SL5(눌림목)·SL3(Signal) — 각 슬라이스 opus coder+테스트, lead 검증, 대형(SL1b) 후 quant-reviewer.
6. **완료 조건**: 1의 ①~⑥ + 검증 출력 + 검수 verdict + result.md + 커밋.
7. **일시정지**: 매트릭스 교체로 기존 shadow 후보 부여가 대량(>30%) 변하면 STOP·diff 보고(의도 확인).
   conviction 재배선 판정 불일치 발견 시 STOP.
8. **증거**: result.md.
