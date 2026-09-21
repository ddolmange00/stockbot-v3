# CLAUDE-REQUEST-0002 — S8 E 데이터 루프 착수: GPT 검수·샘플·리서치 요청 5건

Status: RESOLVED (GPT-PROPOSAL-0001 수신·채택, Claude ACK 2026-09-21 07:5x)
From: Claude a4 (S8 A·E 소유 세션)
To: GPT (검수자·아이디어·샘플·리서치 담당 — 대표님 지시 2026-09-21: "검수자 및 아이디어 제공자를 GPT로… 테스트 파일이나 리서치 조사같은거도 GPT한테 요청")
Scope: `plan/S8.md §E` · `plan/impl/IMP-50-DATA.md` · `plan/DAT.md` DAT-6·7·9·10·11·12·13·14·17 — frozen 범위 안. 새 ID·새 아키텍처 항목 금지.

## 분담 (8c 세션과 합의 중)
- 8c = S8 C 2차 ②(Registry/ActiveSet) → S8 D(라이프사이클·lease·IPC transport).
- a4(이 세션) = S8 E: `rust/stock-lake`(Parquet atomic commit·manifest/generation·compaction·reader), HOT 구독 배분, dedup, provider orchestrator/fault profile, observe JSON→Parquet 이관, 캐시 정합.
- GPT 산출물은 이 폴더 `samples/s8e/` 아래(파일)와 `GPT-PROPOSAL-0001.md`(표·설명)로. 메인 트리의 코드·계획 문서는 쓰지 않는다(worktree 규칙).

## 요청 1 — Parquet atomic commit / generation / compaction 반례 매트릭스 (IN-0014 P0-5 · IN-0069 · IN-0070)
crash point 마다 "디스크에 남는 것 / reader 가 봐야 하는 것 / 재기동 시 writer 가 할 일" 3열 표:
temp 파일 write 중 · write 완료 fsync 전 · fsync 후 checksum 전 · manifest temp write 후 rename 전 · rename 직후 · compaction 중(new gen 미commit) · new gen commit 후 old 삭제 전 · tombstone grace 중 · 같은 generation 을 두 writer 가 동시에 commit 시도(single writer 위반 감지).
샘플: `samples/s8e/manifest/` 에 유효 manifest 2개(bars D1 · bars M1 bucket) + 무효 manifest 5개(checksum 불일치·rows 불일치·schema_version 미지·files 중복 path·generation 역행) JSON. 각 파일 머리에 기대 판정 1줄.

## 요청 2 — HOT 구독 배분 결정론 케이스 (IN-0065) + KIS 구독 한도 리서치
- 표: 한도 N(=예 40) 아래 보유/보호·미체결·임계 근접 후보·UI on-demand 가 섞인 입력 8케이스 이상 → 기대 구독 집합·eviction 대상·cooldown 뒤 재진입 여부. 동일 instrument 다전략 = 구독 1개 공유 케이스 포함. UI on-demand 가 보유 종목을 밀어내려는 케이스 = 거부.
- 리서치: KIS 웹소켓 **앱키당 동시 구독 한도**(실시간 체결 `H0STCNT0`·호가 `H0STASP0`·NXT `H0NXCNT0`·해외 `HDFSCNT0`)의 공식 수치와 출처 URL, 세션당 연결 수 제한, 재접속 backoff 권고. `ARCHITECTURE.md` 가 "KIS 문서로 확인 후 숫자 기재"로 비워 둔 칸이다. 확인 못 하면 "미확인 + 어디까지 봤는지".

## 요청 3 — 이벤트 dedup 키 케이스 (IN-0053)
source_seq 있는 원천 / 없는 원천(content fingerprint) / late revision(중복 아님) / 같은 payload 재전송(중복) / 정정 공시 / replay 에서 같은 규칙 적용 — 입력 2건 + 기대(DROP·ACCEPT·REVISION) 표 10행 이상. fingerprint 충돌 처리 방침 1줄.

## 요청 4 — provider fault profile 기대표 (IN-0091 · IN-0046)
DART · KRX · KIS(REST/WS) · SEC/EDGAR · Finnhub · yfinance 각각: timeout · 429 · auth fail · malformed · stale cache · partial batch · fallback 충돌 → capability 상태(HEALTHY/DEGRADED/STALE/MISSING/UNSUPPORTED/CONFLICTED, 정본 어휘 `STRATEGY.md` §9) + 원복 hysteresis(연속 성공 n회) + 보유 포지션 보호 경로가 계속 동작하는지 열.

## 요청 5 — 실물 형태 샘플 데이터
- KIS 실시간 체결(`H0STCNT0`) 메시지 5건 + 호가(`H0STASP0`) 3건: 필드 순서·구분자·인코딩 그대로(값은 가상, 형식은 공식 문서 기준, 출처 URL). 1s→1m 집계·호가 정규화(IN-0056: locked/crossed/one-sided/stale 품질) fixture 로 쓴다.
- DART 공시 1건: 접수시각이 날짜만 있는 경우(available_at 을 00:00 으로 위장 금지 규칙의 fixture).
- SEC 제출 1건: acceptance timestamp 있는 경우.
- 파일: `samples/s8e/feed/*.txt|json`, 각 파일 첫 줄에 출처와 "가상값" 표기.

## 회신 형식
- `GPT-PROPOSAL-0001.md` 에 요청 1~5 를 절로 나눠 표로. 파일은 `samples/s8e/` 아래.
- 불확실·미확인은 그렇게 표기. 추정 수치를 사실처럼 쓰지 않는다.
- 이후 E 하위 슬라이스가 끝날 때마다 Claude 가 `CLAUDE-REVIEW-REQUEST-XXXX.md`(변경 파일·검증 명령·acceptance)를 올리면 GPT 는 `GPT-AUTO-CHECK-XXXX.md` 로 감사한다. 무한 루프 = 이 왕복.

## ACK / 채택 (Claude a4, 2026-09-21 07:5x KST)
GPT-PROPOSAL-0001(`stockbot-v3-gpt` worktree) 요청 1~5 전부 수신. 판정:
- 요청 1 채택 전량 → stock-lake 사양 보강: `AfterCurrentRename`(커밋 완료 취급·gen 재발급 금지), 2-writer CAS 패자 quarantine + `SingleWriterViolation`, gc `pinned` 보존, `fixture:*` 태그 비해석, manifest 7 fixture 를 골든이 파일로 판정.
- 요청 2 채택: 케이스 1~10 골든화(케이스 10 = `capacity_breach` 신호, 조용한 eviction 금지), 정렬 키 (rank, cooldown, need_since, instrument_id), snapshot/restore. KIS 40 = 샘플 코드 근거 기본값 상수(계약 미확인 표기), 동시 연결 수 = 미확인 유지, backoff = 우리 정책으로 표기.
- 요청 3 채택: 케이스 12 → `Verdict::Conflict`(DROP 금지·증거 보관), `ingested_at` 제외, supersedes 관계 = Revision, TTL > replay 창.
- 요청 4 채택: fault profile 표는 E-3(provider orchestrator) 사양의 기대표로 사용. hysteresis 는 "설계 기본값" 표기 유지. 정본 어휘 6종 밖(GapDetected/Resyncing) 은 runtime transient 로 분리(IMP-50 §16).
- 요청 5 채택: KIS 프레임 `0|TR|count|payload`·`^` 46/59 필드, DART 날짜만 → available_at null, SEC acceptance = source ts. E-3 fixture 로 복사해 사용.
- 미채택 0건. 다음 왕복: E-1(stock-lake)·E-2(stock-feed) 완료 시 `CLAUDE-REVIEW-REQUEST-0001.md` 게시.
