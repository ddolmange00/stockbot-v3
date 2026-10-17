# 리드 a2 노트 (2026-10-18~, 리드 세션 stockbot-v3-a2)

> 실행 계획 = `plan/FINAL-FORM.md`(단위표 상태 열이 진행 표시). 이 파일은 리드만 들고 있는 상태(배정·병합 기록·열린 질문·T2 coder 작업)를 적는다. 빌드·설치 할 일 원장은 그대로 `docs/research/handoff-20261014/6e-lead.md` §2-9·§3·§0-000.

## 1. 편성 (10-18 05:5x)
- T1 매매 의미 = **stockbot-v3-b0** (xhigh) · T3 데스크 + T4.4 수집기 = **stockbot-v3-f1** (high) · T5 정리·문서·골든 = **stockbot-v3-82** (medium).
- T2 안전·실행 · T4.1–T4.3 데이터·리포트 = 리드 coder 에이전트(Opus) — 리드가 직접 지시·병합.
- 보고 = SendMessage `stockbot-v3-a2`. 트랙 인계 = `docs/research/handoff-20261018/t1.md`·`t3.md`·`t5.md`(각 세션이 단위마다 갱신), T2·T4 는 아래 §3.

## 2. 출발 상태
- 통합 머리 `wk/33-tonight-base` 6a14831de(미빌드). 10-18 판독·정리·CCO 반영 = 6e-lead §0-000.
- 커밋: dba6933dd(§0-000 판독) · 56ea5384a(정리·CCO) · 3c86e42a5(정민님 10-18 결정) · 이 계획 커밋.

## 3. T2 · T4 리드 직속 작업 기록
- (배정 뒤 여기에 단위·worktree·커밋·병합 해시를 적는다)
- 10-18 06:0x **T2.1 I1-A** → 리드 coder(Opus) 배정, `C:\t\6e-i1a` wk/6e-i1a. 결정: 'link down' 별도 규칙 없음 — 링크 열림 + room None = room 0 보류(R:9561-9564), execd 부재 중 쌓인 프레임은 실거래 execd 사전검사가 받을 때 다시 거름(근거 file:line 은 커밋 메시지) → manage 시험 하나로 고정. 할 일 = LiveRoom struct 개명(E0428) · 러너+실거래 링크 리그 시험 · rooms() 회귀 · 22fbed432 시험 · 레지스트리 문구. STAGE-BOUNDARIES:199 문구는 리드가 본 트리에 반영.
- 10-18 06:1x **T2.2 venue** → 리드 coder(Opus) 배정, `C:\t\6e-livex` wk/6e-livex: ec25865d7 MED(행 없을 때도 원장 대조) · reasons.v1.json 3코드 · LOW 3 · 빠진 시험 9 · cutover 키 상수. + T2.3(모의 DISABLED + 보유)·T2.4(live-execd 초기화 뒤 OFF 보호 매도·ORPHAN) 설계안만(코드는 리드 검토 뒤). manage.rs·runner.rs·tick.rs 는 T2.1 이 편집 중 — 건드리지 않게 지시.
- 10-18 06:4x **T2.5 설계 입력(리드 제안)**: 익절 지정가도 보호 지정가처럼 '가까울 때만' 건다(익절선 − arm 거리 안 = 걸고, 멀어지면 거둠, 나머지 시간은 토스 백업 손절이 수량을 가짐) — 정민님 결정 8(익절 지정가 다시 걸기)과 10-15 5차 HIGH-2(상주 전량 TP = 백업 손절 0) 동시 충족. 토스 조건주문의 매도 가능 수량 점유는 ON 실측 [U]. 두 손절선(TP1 절반·구조) 순서·백업 손절이 따르는 선 = T1.7(b0)·T2.5. C1·C2 필드 제안 = DESK-1018 §4.1·§4.2.
- 10-18 06:4x T3 착수: DESK-1018 d4e1081a9 승인, worktree `C:\t\ff-t3` wk/ff-t3(e34e69bda). 승인 걸린 것(d3-force·US 옵션 등 §6.2)만 G1 뒤.
- 세션 배정 메시지 10-18 06:0x: b0 = T1.0 설계 · f1 = T3.0 설계(+T4.4 원천 사실 확인) · 82 = T5.1 판정표·T5.2 판단 문서 3개·T5.5 확인·T5.4 원장 초안.

## 4. 병합 기록 (wk/33-tonight-base)
- (머리 이동마다 한 줄: 해시 · 무엇 · lake KNOWN/NO_ROW_RULES 수)
- 10-18 06:1x **a99062857** · wk/84-desk 병합(9d7188afb company_news.v1 KR 분할, 6494d1ed4 네이버 KR 뉴스 수집기·작업) · lake 68/54(count_lake2 선언 = 실제).

## 5. 열린 질문 · 정민님께 올릴 것
- G1: T1.0·T3.0 설계 요약(특히 TP1 거리 상한·TP1 뒤 손절·사이징 등급 값·잡주 규칙 목록).
- 설치 때: STATUS '결정 대기'.
