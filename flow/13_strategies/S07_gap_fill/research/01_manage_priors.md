# S07 갭 되돌림 + S08 이벤트 연속 — 관리 prior 자료조사 (2026-07-05)

> 2트랙. EVENT 쌍을 한 문서로(후보 희소·상호 참조). 검증도: A=피어리뷰·B=실백테스트·C=실무·미검증=명시.

## 1. 외부 근거 요지

- **갭 유형이 선결 게이트** [B·Bulkowski n>1,100]: 1주 내 메움률(상승 갭) area 85% / exhaustion 60% /
  continuation 8% / **breakaway 1%** — "갭은 메워진다"는 area/exhaustion에만 참. 메움 중앙값 3~6일
  (area/exhaustion). 갭 크기 역상관(소형 갭일수록 메움↑). ATR-배수 단위 통계는 미발견.
  https://thepatternsite.com/gaps.html
- **갭 되돌림 관리** [C 수렴]: 스톱 = 풀백 저점/갭 저점 하단(전일 종가 스톱은 비표준 — 도달 = 셋업 무효) ·
  1차 목표 = 갭 상단 회복 → **절반 익절 + 잔량 트레일**. gap-and-go 52%/PF1.7·9:45 컷 = 자기보고 미검증.
- **이벤트 drift 유형 분기** [A/KR]: 어닝 PEAD = 60~90일 창(단 2010s 이후 스프레드 3% 이하 감쇠 — 구문헌
  수치 그대로 prior 금지) · 뉴스 수익 = 무반전 지속 vs 비뉴스 극단 = 반전(Jiang-Li-Wang·1주 보유) ·
  **KR 수주공시(n=6,072) = 익일부터 반전 → 빠른 익절** · 정치테마 = 비이성 과열(연속 전략 배제·질 필터).
  fresh vs stale 뉴스 분기(Tetlock 2011 — 재탕 진입 음의 기대).
  https://www.sciencedirect.com/science/article/abs/pii/S0927538X17305930 (KR PEAD — 양(+) 서프라이즈 drift 大)
- KR PEAD 존재·개인 contrarian이 반영 지연(A) — 어닝계 이벤트는 KR에서 보유 우위 방향.

## 2. 내부 사실 (요지 — file:line은 조사 원문)

- **S07 생산자 1**: `gapdown_reclaim_engine` — 갭다운≥3% ∧ 당일 회복(레인지 상위 60%) ∧ vrat≥2 ∧
  MA200 위 **완료봉** 디텍터 = "어제 회복 확인을 다음날 매매". thesis = **지속형**(gap_continuation_long·
  chase 분류·vwap_loss invalidation) — 이름과 달리 평균회귀 아님.
- **S07 trigger 1순위 premarket_low = 전 파이프라인 미생산**(krx_bar_provider None 하드코딩·emit 0) →
  실질 트리거 = support(채움 5/8). 실표본 사실상 0(8행 중 6행 SWING 동반 primary 탈취·최근 파일 0건).
- **S08 = 이중 반죽음**: 생산자 0(gap_up_continuation은 의도적 vote-only) + catalyst_confirm **dead gate**
  (catalyst_age_sec 생산자 없음 — activation에서 자동 탈락·실동작은 rvol_confirm뿐). news_velocity는
  vote-only·timestamp 미탑재. → **값 주입 = 사문**(S03d 동형).
- eod_flatten 둘 다 False = 명시 설계(이벤트=오버나이트 허용·테스트 핀). 사다리 비소속. others 핀 실측 4
  (S01·S03d·S07·S08) — S07 주입 시 3.

## 3. 미검증 잔여 (shadow/후속 확정)

① S07 tp1 0.5 차등(표본 0 — 후보 등장부터 관찰) ② 갭 유형 분류 게이트 미구현(breakaway 배제 —
디텍터 개선 입력) ③ premarket_low 생산자 부재 ④ S08 생산자+catalyst 인프라(AB-0004) ⑤ 수주공시
익일-익절 유형 분기(미래 디텍터 설계 입력·유형 테이블 §1).
