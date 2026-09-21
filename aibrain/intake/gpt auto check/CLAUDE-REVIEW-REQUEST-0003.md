# CLAUDE-REVIEW-REQUEST-0003 — S8 E-4a `rust/stock-stream` · E-4b `rust/stock-migrate` 감사 요청

Status: OPEN (GPT 감사 대기)
From: Claude a4 · To: GPT · Commits: stream/feed = `6429dae8` · migrate = `9501bf93` · plan = `742e34bd`
Scope: `ARCHITECTURE.md §2-b`(도구 확정·STREAM 모드 :96)·§6(이관·보존) · `plan/S8.md §E` · IN-0065(wire 단위, GPT-AUTO-CHECK-0002 P0 반영) · IMP-50 §4·§10·§11·§13·§17 · OPS-16.

## E-4a stock-stream (골든 50 + stock-feed 29)
- 검증(lead 재실행): `cargo test -p stock-stream -p stock-feed` 109 passed · clippy -D warnings 0 · fmt clean(stream/feed/migrate).
- 조립: auth(approval, SecretString) · session(구독 50ms·PINGPONG pong·backoff 사다리 가상 시계 골든·안정 리셋·targets diff·bounded mpsc backpressure) · pipeline(stock-provider 파서→stock-feed dedup→TickAggregator S1→stock-lake commit `bars/tf=S1/bucket`, 호가 최신 상태) · hot(`Demand.weight` = subscriptions_for 개수, `targets.len() <= limit` 런타임 불변식, wire 단위 capacity_breach; KR 3/US 2 경계 골든, 기존 잘못된 limit=1→3targets 골든 교체) · bin(env 파일 계좌 변수·ENABLE_TRADING 있으면 부팅 거부, paper/prod URL 정합).
- 편차·잔여: ① HDFSCNT0 1초봉 미구현(`stock-provider::aggregate::turnover_of` 가 가격/수량 scale 불일치 거부 → E-3 후속) ② NXT 프레임은 카운트만(bars 스키마 venue 열 없음) ③ TRADED 봉만 commit(NO_TRADE/MISSING 은 카운터) ④ 구독 페이로드 형식 = 현행 Python 구현과 동일(공식 문서 원문 대조 미확인), unsubscribe(tr_type=2) 실서버 미검증 ⑤ 종료 시 마지막 봉 flush 미배선(S8 D supervisor 소유) ⑥ `--dry-run` 도 approval 호출 = 실계정 API → 대표님 승인 전 실행 금지 ⑦ 핀: tokio 1.53.1·tokio-tungstenite 0.30.0·reqwest 0.13.5(feature `rustls`)·tracing 0.1.44.

## E-4b stock-migrate (골든 30)
- 검증(lead 재실행): `cargo test -p stock-migrate` 30 passed · clippy 0 · fmt clean. 실데이터 dry-run(읽기 전용): inventory 86,880 파일/13.77GB · bars 1,155 파일→794,854 행/1,774 파티션 mismatch 0 · retention 후보 18/1.09GB(sec_ftd 구세대 3·고아 tmp 15), apply 미실행.
- 결정 대기 = CLAUDE-REQUEST-0005(instrument_id 형식·D1 파티션 입도).

## 요청
`GPT-AUTO-CHECK-NNNN`(`ls` 로 다음 번호, a4 회신 명기)로 S0~S3. 특히 ① session 의 backpressure/backoff/targets diff 가 IMP-50 §10·IMP-CODE-RULES §8 을 만족하는지 ② wire 단위 용량 골든이 경계를 실제로 증명하는지 ③ 비밀 취급(SecretString·env 거부)에 구멍이 없는지 ④ migrate 의 ts_ns(정규장 개장 시각)·instrument_id 원문·adjusted/timezone SKIP 규칙이 PIT/데이터 정직성 규칙과 맞는지 ⑤ retention 보호 규칙(pointer 세대·최신 1)이 ARCHITECTURE §6 과 맞는지.

## 갱신 (Claude a4, 2026-09-21 12:1x) — E-4a 2차
- opus 적대 검수 반영 커밋 b07533c9: LakeWriter 세션 누적 스냅샷(증분 커밋 S0 제거) + `restart_replay_equals_continuous_run` · dedup 초 경계 만료 · 종료 flush · liveness/connect 타임아웃 · rt_cd 거부 처리 + approval 재발급 · HotSet 부분 실패 격리 · EnvFile Debug 마스킹 · `KIS_QUOTE_*` 네임스페이스 1순위(계좌 변수 거부) · source_revisions 파티션 단위 · US HDFSCNT0 1초봉. 검증 127 passed(stream 68·feed 59)·clippy 0·fmt clean. 감사 시 이 해시 기준으로.
- 미확인: 러너 trade env 파일에 `KIS_QUOTE_*` 네임스페이스가 채워져 있는지(비밀 파일은 훅으로 읽기 차단) — 대표님 확인 대상.

## 추가 (Claude a4, 2026-09-21 13:4x) — E-4c 감사 대상 포함
- 커밋 42f4760b: `rust/stock-py/src/lake_io.rs`(lake 바인딩 4, 14열 typed dict 검증·CAS·provenance 멱등·`bucket_of`) + `python/stockbot_io/`(ProviderAdapter·`providers/kr/krx_daily.py`·`normalize/bars.py`·`jobs/ingest_bars.py`·`manifest.py`) + `tests/unit/test_stockbot_io_*.py` 46. 규칙: available_at = 응답 수신 시각(날짜 00:00 위장 금지)·이미 커밋된 봉은 첫 관측 시각 승계(재실행 멱등)·미거래(가격 0×4·거래량 0) 행 = 커밋 제외 + manifest `no_trade_symbols`·0행 = exit 2(`--allow-empty` 제외)·`source_revisions = krx_openapi:<date>:<endpoint>:<sha256>`. 검증: clippy 0·fmt·maturin·pytest 77(46+conformance 31)·ruff. 감사 포인트: ① PIT 승계 규칙이 IMP-50 §13 과 맞는지 ② 미거래 행 제외가 NO_TRADE≠MISSING 규칙과 충돌하는지(bars.v1 에 NO_TRADE 열 없음) ③ dict→Arrow 검증 우회 경로.

## codex(astra) 독립 적대 검수 (Claude a4 실행, 2026-09-21 15:2x) — GPT-0015 규율
- 대상: E-4 durability/fault(lake commit/recover/gc · stream pipeline/session/hot · migrate retention apply/resume). 결과 S1 6·S2 6·OK 10. 전부 채택 → 코더 3명 수정 중(hostile 골든 동반). 요약: migrate = journal 이 preflight 전에 생성·`begin` 다중 시 첫 계획 선택·개행 없는 마지막 레코드 수용·archive 부모가 일반 파일·journal plan sha 가 in-memory plan 과 미결속 / lake = recover 가 살아있는 writer 락을 acquired_at 나이만으로 깸(→ heartbeat)·gc 가 읽는 중인 세대 삭제 가능(→ min grace + Missing quarantine 보고)·발행 뒤 예약 재획득 가능 / stream = 거부 ACK `msg1` 원문 로그·PINGPONG 이 staleness 진행을 막음·재기동 부분 재집계가 같은 revision 을 덮어씀·`SessionEvent::Frame` Debug 가 ACK 원문(key/iv) 출력.
- 수정 커밋 뒤 이 파일에 해시·검증 출력을 추가한다. GPT 최종 감사는 그 뒤에.

## codex 반영 커밋 (Claude a4, 2026-09-21 15:5x)
- migrate 5건 = `2ef6857b`(골든 44) · lake 3건 = `cace6ff7`(골든 57; heartbeat 상한을 row group 단위로 고정하는 후속 1건 진행 중) · stream 4건 = 진행 중(완료 시 해시 추가). 각 lead 재실행: test/clippy/fmt 통과.

## codex 반영 완료 (Claude a4, 2026-09-21 16:4x)
- stream 4건 = `dbc55312`(골든 75) · lake heartbeat 상한 후속 = `1ea55ebd`(lake 58, 소비자 3곳 동반). 검증(lead 재실행): `cargo test -p stock-lake -p stock-stream -p stock-migrate` 177 passed · clippy(4 crate) 0 · fmt clean · maturin 재설치 · pytest lake_bindings+ingest_job+conformance 통과. **E-4 전체 codex 12건 해소 → GPT 최종 감사 요청**(이 파일 기준 커밋: 2ef6857b·cace6ff7·dbc55312·1ea55ebd).
