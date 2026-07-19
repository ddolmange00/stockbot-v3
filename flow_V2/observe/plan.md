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
| SH-2.2 | foreign-member·short·sector·microstructure provider 생산자/소비자 배선과 평일 응답 검증 — **실시간 섹터 자금이동은 `FHPUP02140000`(1콜·업종 자금 벌크) 장중 probe 후 일-EOD sector_rs 의 장중 승격(W1)까지 포함**. ⚠️섹터 probe 스크립트는 **미배치** — `FHPUP02140000` endpoint path·params·응답 구조가 저장소·네트워크로 미확인이라 추측 스크립트 금지(§3-A). KIS 문서로 path/params 확정 후 기존 probe 패턴(`build_quote_client`+`TraderEnvGuard`)으로 작성 | fixture + 평일 probe + candidate provenance |
| ~~SH-2.3~~ | **보류 확정(2026-07-19, owner 위임 판단)** — Phase 1은 정규장 shadow 완성이 목표, NXT 프리/애프터는 미시구조가 얇아 리스크가 크다. 제외 아닌 보류, Phase 1 완료 후 재판단. dangling 경고는 실재하지 않았다(`scan_profile.py`가 `runnable=False`+`not_runnable_reason`으로 이미 정직하게 fail-fast) | 판정 기록 — 코드 무변경 |
| SH-2.4 | 완료봉·watermark·stale·provider provenance를 후보와 판단까지 유지 — **stale 임계(`STALE_PROTECTION_GRACE/ALERT/MAX_AGE`)는 shadow `snapshot_age_sec` 실분포로 prior 보정**. ✅ **신선도 나이 영속 배선(2026-07-20)**: `ShadowPosition.max_data_age_sec_seen`(manage running max) → `ClosedOutcome.max_data_age_seconds`(구 하드코딩 None 해소)·D7 persist/restore — stale 분포 측정 substrate 확보(SH-7.4 measure6 stale-block율 원천). 잔여=실분포 수집(장중)·임계 보정·live 경로(trade_journal_sink) 배선(점화 시) | round-trip·재시작 테스트 + 분포 리포트 |
| SH-2.5 | 실제 앱키 단위 호출 예산과 tick budget 고정 — 선결 ①**prod 콜지연 probe**(장중 quote 키 `inquire-price` ×20 → p50/p95·**≤0.3s/콜이면 구 신선도 S2 3건 강등 판정**) — **스크립트 배치 완료**(`scripts/probe_kis_call_latency.py`, `.venv/bin/python -m scripts.probe_kis_call_latency`, read-only quote-only, ast/ruff/--help 검증·**실행=월요일 장중**) ②벌크 시세(`FHKST11300006`·30종목/콜) — 스크립트에 fail-closed 게이트(exit 2): TR_ID·30종목 의도만 저장소 확인, **path·params·응답 심볼필드 확정 완료(2026-07-20 lead 1차출처)** — `intstock-multprice`·`FID_COND_MRKT_DIV_CODE_1..30`+`FID_INPUT_ISCD_1..30`·`inter_shrn_iscd`. probe 기본값 배선(override 인자만 잔존) ③~~legacy 예산 키 제거~~ **완료(2026-07-19)** — 공통 `CANDIDATE_SNAPSHOTS_PER_TICK` 단일·회귀 3건. ⚠️**probe 는 별도 프로세스라 live bot 과 in-process limiter 미공유 = 같은 앱키 호출예산 소모** — 별도 `KIS_QUOTE_APP_KEY` 또는 장중 예산 여유 선확인(owner) | 호출 카운터·rate-limit 실측 + probe 기록 |
| SH-5.3 | reject/accepted 코호트에 같은 시점 계약 제공 | look-ahead 회귀 테스트 |
| SH-2.6 | **매크로 오버레이 1차**(BOK 금리·환율 — 현재 probe 스크립트만·신호/브리핑 소비 0인 유일 전면 부재축) — 자료조사→prior 설계→소비처(브리핑 우선·레짐 결합은 owner 판단) | 설계 문서화 + owner 1회 승인 + 소비 배선 근거 |

## 보류 후보

- KIND/DART 기반 실적 예정일 보강: L3 패턴 역산+L4 법정기한은 `kr_earnings_calendar.py`로 가동 중 — 잔여 = **L1 KIND IR일정 스크래핑(엔드포인트 probe — robots 명시 금지 없음 확인·IR일정 .do 404)과 L2 DART IR공시 본문 파싱**. rows 병합 플러그인 자리에 SH-2.2로만 연다.
- 거래량 피벗·NXT 신호·추가 외부 API는 SH-1 범위 승인 전 선제 구현하지 않는다.

## 완료 조건

`provider → orchestration → candidate/context → scenario/measurement consumer`가 실제 런타임에서
관통하고, 결측·지연·휴장·호출 실패가 문서화된 정책대로 처리돼야 한다.
