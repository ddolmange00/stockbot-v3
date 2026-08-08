# Observe — Phase 1 계획

> **소유 SH:** SH-2, SH-5 일부. 현재 구현 사실은 [README.md](README.md), 전체 순서는
> [../PLAN.md](../PLAN.md)를 따른다.

## 목표와 경계

완료봉·시점·출처가 검증된 시장 데이터를 제한된 호출 예산 안에서 생산한다. Observe는 후보와
시장 컨텍스트를 만들지만 주문·포지션 결정을 소유하지 않는다.

## ✅ 검증된 기준선

- 일봉·분봉·호가·시장 컨텍스트용 provider와 scan orchestration의 기본 구조가 `trade/observe/`에 있다.
- 완료봉·watermark·stale·provenance 계약 일부가 구현돼 있다.
- 존재하는 provider가 모두 프로덕션 런타임에서 조립·발화된 것은 아니다.

## 열린 작업

| SH-ID | 작업 | 완료 증거 |
|---|---|---|
| SH-2.1 | 동일 KIS 앱키 limiter의 단일 cap 계약과 충돌 시 boot failure | 설정 분기 테스트 + 실제 조립 경로 대조 |
| SH-2.2 | foreign-member·short·sector·microstructure provider 생산자/소비자 배선과 평일 응답 검증 — **실시간 섹터 자금이동은 `FHPUP02140000` 장중 probe 후 일-EOD sector_rs 의 장중 승격(W1)까지 포함**. **`FHPUP02140000` 장중 실응답 확정(2026-08-03 월요일 12:5x)**: probe 는 SH-8 에서 배치돼 있었고(`scripts/probe_kis_krx_replacement.py` — 구 "미배치" 서술은 낡은 것) `fetch_sector_quotes` 로 **38개 업종 벌크 1콜** 수신(대형주 -4.90%·소형주 +1.17% 등 실값). 잔여 = sector_rs 장중 승격(W1) 구현 | fixture + 평일 probe + candidate provenance |
| ~~SH-2.3~~ | **보류 확정(2026-07-19, owner 위임 판단)** — Phase 1은 정규장 shadow 완성이 목표, NXT 프리/애프터는 미시구조가 얇아 리스크가 크다. 제외 아닌 보류, Phase 1 완료 후 재판단. dangling 경고는 실재하지 않았다(`scan_profile.py`가 `runnable=False`+`not_runnable_reason`으로 이미 정직하게 fail-fast) | 판정 기록 — 코드 무변경 |
| SH-2.4 | 완료봉·watermark·stale·provider provenance를 후보와 판단까지 유지 — **stale 임계(`STALE_PROTECTION_GRACE/ALERT/MAX_AGE`)는 shadow `snapshot_age_sec` 실분포로 prior 보정**. ✅ **신선도 나이 영속 배선(2026-07-20)**: `ShadowPosition.max_data_age_sec_seen`(manage running max) → `ClosedOutcome.max_data_age_seconds`(구 하드코딩 None 해소)·D7 persist/restore — stale 분포 측정 substrate 확보(SH-7.4 measure6 stale-block율 원천). 잔여=실분포 수집(장중)·임계 보정·live 경로(trade_journal_sink) 배선(점화 시) | round-trip·재시작 테스트 + 분포 리포트 |
| SH-2.5 | 실제 앱키 단위 호출 예산과 tick budget 고정 — 선결 ①**prod 콜지연 probe 실행 완료(2026-08-03 월요일 장중 12:5x·러너 정지 = 예산 무경합)**: `inquire-price` ×20 → **p50 0.128s·p95 0.132s·max 0.259s → `DOWNGRADABLE` 판정(≤0.3s 충족)** — 구 신선도 S2 3건 강등 근거 확보(강등 반영은 후속). 같은 실행에서 벌크 `FHKST11300006` rt_cd=0·30행·0.14s 실응답(단 기본 파라미터가 동일 종목 반복이라 distinct_symbols=1 — 다중 종목 구분 검증은 미완) ②벌크 시세(`FHKST11300006`·30종목/콜) — 스크립트에 fail-closed 게이트(exit 2): TR_ID·30종목 의도만 저장소 확인, **path·params·응답 심볼필드 확정 완료(2026-07-20 lead 1차출처)** — `intstock-multprice`·`FID_COND_MRKT_DIV_CODE_1..30`+`FID_INPUT_ISCD_1..30`·`inter_shrn_iscd`. probe 기본값 배선(override 인자만 잔존) ③~~legacy 예산 키 제거~~ **완료(2026-07-19)** — 공통 `CANDIDATE_SNAPSHOTS_PER_TICK` 단일·회귀 3건. ⚠️**probe 는 별도 프로세스라 live bot 과 in-process limiter 미공유 = 같은 앱키 호출예산 소모** — 별도 `KIS_QUOTE_APP_KEY` 또는 장중 예산 여유 선확인(owner) | 호출 카운터·rate-limit 실측 + probe 기록 |
| SH-5.3 | reject/accepted 코호트에 같은 시점 계약 제공 | look-ahead 회귀 테스트 |
| SH-2.6 | **매크로 오버레이 1차**(BOK 금리·환율 — 현재 probe 스크립트만·신호/브리핑 소비 0인 유일 전면 부재축) — 자료조사→prior 설계→소비처(브리핑 우선·레짐 결합은 owner 판단) | 설계 문서화 + owner 1회 승인 + 소비 배선 근거 |

## 보류 후보

- KIND/DART 기반 실적 예정일 보강: L3 패턴 역산+L4 법정기한은 `kr_earnings_calendar.py`로 가동 중 — 잔여 = **L1 KIND IR일정 스크래핑(엔드포인트 probe — robots 명시 금지 없음 확인·IR일정 .do 404)과 L2 DART IR공시 본문 파싱**. rows 병합 플러그인 자리에 SH-2.2로만 연다.
- 거래량 피벗·NXT 신호·추가 외부 API는 SH-1 범위 승인 전 선제 구현하지 않는다.

## SH-9 — aibrain 이식 데이터 공급 (데이터 소유 계층 · 큐 = `../PLAN.md` SH-9)

**SH-9.1 틱·호가 데이터 SSOT** — 오더플로 신호(→`strategy/plan.md` §SH-9.1)의 선결 데이터원.
- 틱 체결(delta 부호)·`intstock` 호가 10단 depth(잔량 `None≠0.0`). 실시간 파이프 = **최중량**.
- **콜예산·지연 실측 선행**(SH-2.5 벌크시세 probe와 형제) — 틱 폴 주기가 tick/heartbeat 예산을
  넘지 않는지 확정 전 배선 금지. 완료봉·watermark·provenance(SH-2.4)를 틱 집계에도 유지.

**SH-9.3 MOTIE 수출입 동향 fetch** — 산업부 월간 품목별 수출액(무료·공식·월 1일). AB-0004 축.
- release-date PIT 앵커(발표일 이후만 소비, look-ahead-safe). 섹터 매핑(반도체·이차전지·자동차 등).
- **검증 게이트 = 24개월 ↔ 섹터지수 상관 백테스트** 통과 시에만 strategy 섹터 soft-weight 로 승격.
  DART/BOK 처럼 데이터읽기 키 경로(주문능력 0). Phase 밖 알파 — owner 우선순위 판단 후 착수.

## 완료 조건

`provider → orchestration → candidate/context → scenario/measurement consumer`가 실제 런타임에서
관통하고, 결측·지연·휴장·호출 실패가 문서화된 정책대로 처리돼야 한다.
