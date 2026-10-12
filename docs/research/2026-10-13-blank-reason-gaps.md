# 백엔드 사유 공백 목록 — 값이 null 인데 사유가 없는 필드 (2026-10-13)

- **요청**: 정민님 10-13 04:1x 원문 "모르는값은 … 알수없음 이따구로 해두면 뭔 의미냐 그게 오류때문이면 오류, 이런식으로 명시를 정확하게". 리드 46 이 이 문서로 백엔드 담당을 정한다.
- **화면 쪽은 끝났다**: wk/5a-brief ecd7fc3d.
  - 값이 없으면 서버가 준 원인을 문장으로 보인다(`ui/desk/src/lib/blank.ts`). 원인은 다섯 갈래다: 오류 · 지연 · 준비 중 · 판정 불가 · 품질 코드.
  - 서버가 값도 사유도 보내지 않으면 화면은 그 사실을 그대로 쓴다: **"서버가 값도 사유도 보내지 않음"**(`NO_REASON`).
  - 아래 표는 그 문장이 화면에 뜰 수 있는 자리다. 백엔드가 사유 코드를 더하면 원인 문장으로 바뀐다.
- **근거**: 화면 정리 때 파일·줄 단위로 대조한 자리(세 개 정리 조각 보고, 5a 표본 확인). 화면 줄 번호는 ecd7fc3d 기준이다. 서버 쪽 줄은 따로 대조하지 않았다 — 필드 이름은 데스크 가드(`ui/desk/src/lib/data/*.ts`)의 이름이다.

## 0. 첫 줄 제안 — 공통 규칙

**값 null ⇒ 같은 객체에 `blank_reason`(또는 `<필드>_blank_reason`) 필수.** 이 규칙을 백엔드 surface 계약(`plan/UI.md` §14 머리 규칙과 `surface_http` 응답 생성)에 넣는다.

- **지금 상태**
  - 데스크 가드 `blankReasonRequired` 는 이름과 달리 null 을 받는다.
  - `boolOrNull` · `strOrNull` 필드 다수는 짝이 되는 사유 칸이 아예 없다.
  - 그래서 값 null 과 사유 null 이 함께 통과한다.
- **사유는 닫힌 코드 + 원문 두 겹으로 둔다.**
  - 코드는 아래 다섯 갈래 중 하나다.
    - `ERROR`: 원천 · 메시지 · 시각을 붙인다.
    - `STALE`: 마지막 값의 시각을 붙인다.
    - `NOT_READY`: 진행도(가진 것/필요한 것)를 붙인다.
    - `UNJUDGEABLE`: 어느 입력이 어떤 품질인지 붙인다.
    - `NOT_APPLICABLE`: 해당 없음이다. 화면은 '—' 만 남긴다.
  - 원문은 사람이 읽는 문장이다.
- **계약 시험**: 각 표면 골든에 "null 값 옆 사유 null 0건" 단언을 추가한다.
- **데스크 대응**: 규칙이 들어오면 데스크 가드는 `값 null ∧ 사유 null` 을 계약 위반(`ContractError`)으로 바꾼다. 그 뒤 `NO_REASON` 자리는 사라진다.

## 1. 표면별 필드

표의 칸
- **필드**: 데스크 가드 이름이다.
- **지금 null 동작**: 서버가 null 을 보낼 때 무엇이 함께 오는가.
- **필요한 사유**: 이 문서가 제안하는 코드와 붙일 값.

### ui.runtime_paper.v1 (모의 계좌 · 대회 · 대조)
| 필드 | 지금 null 동작 | 필요한 사유 |
|---|---|---|
| `venue.order_capability` · `new_risk_ready` · `notices_connected` | 셋이 행 단위 `blank_reason` 하나를 같이 쓴다(구 execd 빌드는 키 자체가 없음) | 필드별 사유. 키 없음 = `NOT_READY`(execd 판본), 연결 끊김 = `ERROR`(통보 소켓 원문) |
| `broker_cash.source_tr` | 사유 칸 없음 | `NOT_READY`(조회 전) · `ERROR`(TR 응답 원문) |
| `unknown_orders[].instrument_id/name/symbol` | 셋 다 null 가능, 사유 칸 없음 | `UNJUDGEABLE`(주문 원장에 종목 키 없음 — 어느 원장 행인지) |
| `contest_blank_reason` · `unknown_orders_blank_reason` · `reconcile_divergence_blank_reason` · `entries_blank_reason` | 값 null 과 함께 null 가능 | 각 목록이 비거나 null 인 까닭(`NOT_READY`/`ERROR`) |
| `contest_return` | 정의 [U](결제 전 매수 대금)인데 status `LIVE` | `UNJUDGEABLE` 표지 + `definition_uncertain` 을 status 판정에 넣기(검수 G-16) |

### ui.runtime_venue_compare.v1
| `shadow_blank_reason` | Shadow 쪽 null 과 함께 null 가능 | `NOT_READY`(Shadow 장부 미기록) · `ERROR` |
|---|---|---|

### ui.runtime_auto.v1 · ui.runtime_portfolio.v1 · ui.runtime_review.v1 · ui.runtime_review_attribution.v1 · ui.runtime_candidate.v1
| 필드 | 지금 null 동작 | 필요한 사유 |
|---|---|---|
| `MarkBlock.source` | source 와 `blank_reason` 이 같이 null 가능 | `NOT_READY`(기준가 게시 전) · `STALE`(as_of) |
| `control` 행(킬·진입 정지)의 사유 | `controlLine` reason 이 null 가능 | 판독 불가 = `ERROR`(원문), 미기록 = `NOT_READY` |
| `sessions[].blank_reason` | 세션 행 null 값과 함께 null | `NOT_READY`(봉인 전) |
| `thesis.blank_reason` | 논지 null 과 함께 null | `NOT_READY`(관리 기록 없음) |
| `nav_history[].valuation_blank_reason` | 평가 NAV null 과 함께 null | `STALE`/`NOT_READY` |
| `attribution.trades[].blank_reason`(청산일) | 청산일 null 과 함께 null | `NOT_APPLICABLE`(열린 로트) 구분 |
| `entry_paths[]` UNKNOWN 의 `blank_reason` | null 가능 | `UNJUDGEABLE`(어느 링크가 없는지) |
| `packages[].blank_reason`(판본) | 판본 null 과 함께 null | `ERROR`(레지스트리 읽기) · `NOT_READY` |
| ShadowBook `book_blank_reason` · `execution_blank_reason` | 장부·체결이 모두 null 일 때 둘 다 null 가능 | 각각 `NOT_READY`/`ERROR` |
| 로트의 실보유 여부 | 없음 — 수량 0 OPEN 로트가 보유로 실림(검수 G-07) | `held: bool` 필드 + 진입 대기 사유 |
| 로트의 무효선 X | 없음 — 포지션 행에 `structure_floor` 없음 | 로트가 동결한 X 를 싣기(정민님 X/H 구분 요청) |

### ui.runtime_gates.v1 · ui.scenario_request.v1
| 필드 | 지금 null 동작 | 필요한 사유 |
|---|---|---|
| `GateItem.gate`(막은 게이트 번호) | 사유 칸 없음 | REFUSED 인데 번호 null 이면 `UNJUDGEABLE` |
| `scenario_request.gates[].passed` | `boolOrNull`, 사유 칸 없음 | 판정 못 한 게이트의 사유(`NOT_READY`: 입력 이름) |
| 게이트 미리보기의 생존 | 러너가 멈춰도 마지막 판정이 "지금"(검수 G-04) | heartbeat 를 이어 `STALE`(마지막 판정 시각) |

### ui.discover.v1 · ui.watchlist.v1 · ui.candidate_detail.v1 · ui.screener.v1 · ui.symbol_quick.v1
| 필드 | 지금 null 동작 | 필요한 사유 |
|---|---|---|
| `rows_blank_reason` | 행 null 과 함께 null 가능 | `NOT_READY`/`ERROR` |
| `runner.blank_reason` · `runtime_source.blank_reason` | 러너 블록 null 과 함께 null 가능 | `ERROR`(DB 읽기 원문) |
| 스크리너 `receipts/tag_edge/factor_screen_blank_reason` | 블록 null 과 함께 null 가능 | 블록별 `NOT_READY`/`ERROR` |
| `mini_chart.rows_blank_reason` | 봉 null 과 함께 null 가능 | `NOT_READY`(진행도: 봉 n/필요) |
| `WatchRow.blank_reason` | 시장·등록 경로가 행 사유 하나를 같이 씀 | 칸별 사유 |
| `runner_join_blank_reason` | 러너 결합 null 과 함께 null | `ERROR`/`NOT_READY` |
| `CandidateDetail.blank_reason` | 편입 경로·거래일이 행 사유 하나를 같이 씀 | 칸별 사유 |
| `why.supply.source_unit` | 사유 칸 없음 | `UNJUDGEABLE`(원천 계약에 단위 표기 없음) |

### ui.safety.v1 / v2 (셸 경보등 · 안전 서랍)
| 필드 | 지금 null 동작 | 필요한 사유 |
|---|---|---|
| `mode` · `env` · `order_capability` · `pending_control_requests` · `owner_requests.*` | 최상위 `blank_reason` 하나에 기댐 | 필드별 사유. `order_capability` 는 원천 표기도 추가(구 수집 작업 값, 검수 G-15) |
| `runner.alive` | `boolOrNull`, `runner.blank_reason` null 가능 | `ERROR`(감독기 문서 읽기) · `NOT_READY` |
| `other_venues[].on` | `boolOrNull`, 사유 칸 없음 | 판독 불가 사유 |
| `services[].supervisor.running` · `phase` | 사유 칸 없음 | 감독기 문서 `ERROR`/`STALE`(문서 시각) |
| `surface_snapshot.status/as_of/blank_reason` | 셋 다 null 가능 | `NOT_READY`(첫 스냅샷 전) |

### ui.data_health.v1 (시스템 › 데이터)
| 필드 | 지금 null 동작 | 필요한 사유 |
|---|---|---|
| `fence` · `fence_blank_reason` | 둘 다 null 가능 | `ERROR`/`NOT_READY` |
| `rust_marker.present` · `legacy_manifest.present` | `boolOrNull`, `blankReasonRequired` 가 null 허용 | 판독 실패 사유 |
| `sqlite_artifacts[].present` | 사유 칸 없음 | 판독 실패 사유 |
| `legacy_daemon_detected` · `legacy_autostart_detected` | `boolOrNull`, 감독기 사유 null 가능 | 스캔 실패 사유 |
| `package_readiness.reason` | 문자열 null 가능 | `NOT_READY`(탐침 미추종 — 진행도) |
| `members[].version` | 멤버별 사유 칸 없음 | 레지스트리 읽기 사유 |
| 일봉 적재 결과 행 | `exit:5 unpublished` 를 데스크가 실패로 셈(검수 G-25) | 날짜별 `kind`(LOADED/REFILL/SKIPPED/UNPUBLISHED/FAILED) |

### ui.human_command_receipt.v1 · ui.human_command.v1
| 필드 | 지금 null 동작 | 필요한 사유 |
|---|---|---|
| `receipt.kind` 를 모를 때 | 사유 칸 없음 | 영수증 `blank_reason` 추가 |
| `revision_blank_reason` · `reason_blank_reason` | 값 null 과 함께 null 가능 | `NOT_READY`(개정 미판독) |

### ui.account.v1 (토스 계좌)
| 필드 | 지금 null 동작 | 필요한 사유 |
|---|---|---|
| `capital.status` · `capital.blank_reason` | 둘 다 null 가능 | `ERROR`/`STALE`(동기 시각) |
| `nav_blank_reason` · `cash.blank_reason` | 값 null 과 함께 null 가능 | `STALE`(마지막 동기) · `ERROR` |
| 체결 행의 시장 | `name_blank_reason` 만 있음 | 시장 칸 사유 |
| `curve[].blank_reason` | 곡선 날 null 과 함께 null | `NOT_READY` |
| `realized.periods[].blank_reason` | `blankReasonRequired` 가 null 허용 | `STALE`(동기 LIVE 아님) — 기간 창은 실현 손익과 분리해 늘 싣기(검수 G-19) |

### ui.event_radar.v1 · ui.briefing.v1 · ui.session_report*.v1 · ui.runtime_holding_events.v1 · ui.calendar.v1
| 필드 | 지금 null 동작 | 필요한 사유 |
|---|---|---|
| `facts[].locator` | 키 없음 가능 | `NOT_APPLICABLE`/`UNJUDGEABLE` |
| `interpretation` + `blank_reason` | 둘 다 null 가능 | `NOT_READY`(해석 대기) · LLM 끔 사유 |
| `ai_note.model` | 사유 칸 없음 | LLM 꺼짐 사유(개발 중 LLM 정지) |
| `ai_notes.blank_reason` · `products_ai.blank_reason` · `ai.blank_reason`(available=false) | null 가능 | 같은 LLM 사유 |
| `EventSymbol.market` | 사유 칸 없음 | `UNJUDGEABLE`(심볼 사전에 없음) |
| `earnings.rows[].basis` | null 가능 | 기준 원천 사유 |
| 보유 일정 축 `axes.*.blank_reason` + `error` | 둘 다 null 가능 | 축별 `ERROR`/`NOT_READY` |
| `positions` + `positions_blank_reason` | 러너 원천 READY 인데 둘 다 null 가능 | `NOT_READY` |
| 지수 `suspect: true` 인데 `suspect_reason` null | 사유 없음 | 의심 근거 원문 |
| 보드 `unchanged` 수 | null + 사유 없음 | `NOT_READY` |
| 사실 페이지 `refusal` | `data` null 인데 `refusal` null 가능 | 거부 사유 |
| 레인 건수 | 건수 null, 레인 status·capability 없음 | 레인별 status |
| `gap_forecast.state.status` | null 가능 | `NOT_READY` |

### ui.report_library.v1 · ui.knowledge.v1 · ui.sector_graph.v1 · ui.market_map.v1 · ui.sector_tree.v1 · ui.rs_rotation.v1
| 필드 | 지금 null 동작 | 필요한 사유 |
|---|---|---|
| 자료 항목 `broker/published/target/opinion` | 각 `*_blank_reason` null 가능 | 추출 실패 사유(추출기·쪽) |
| `processed_relpath` · `extractor` · `summary.target_basis` | 사유 칸 없음 | 처리 단계 사유 |
| 지식 항목 발행일·원 파일 | 사유 칸 없음 | 원천 사유 |
| `GraphRow.mcap` · `MapNode.mcap` · `GraphField.mcap_sum` | 사유 칸 없음 | 시총 원천 `NOT_READY`/`STALE`(as_of) |
| 회전 좌표 x/y · `share_blank_reason` | 좌표·사유 같이 null 가능 | `NOT_READY`(창 길이 n/필요) |
| 미장 소분류 `industries_blank_reason` | null 가능 | 분류표 원천 사유 |
| `bot.runtime_source` | 블록 통째 null | `ERROR`/`NOT_READY` |
| 잘린 목록의 `<키>_total_count` | 키 없음 가능(잘림 표지만) | 총수 필수 |
| 지도 없음 `why` | null 가능 | 사유 필수 |

### ui.instrument_chart.v1 · ui.instrument_overview.v1 · ui.symbol_plan.v1 · ui.setup_screen.v1 · ui.instrument_outlook.v1
| 필드 | 지금 null 동작 | 필요한 사유 |
|---|---|---|
| `price_basis.applied_actions[].ex_date` | null 가능 | 원장 행의 결측 사유 |
| 수집기 상태 FAILING 인데 `detail` null(차트·호가) | 사유 없음 | 실패 원문 |
| `investor_daily.value_unit` | null 가능 | `UNJUDGEABLE`(원천 단위 표기 없음) |
| 지표 판정 gap | null 가능 | 판정 불가 입력 |
| 관측 태그 `reason` | null 가능 | 태그별 사유 |
| 계획 `market` + `market_blank_reason` | 둘 다 null 가능 | `NOT_READY` |
| 선정 품질 `fund_scope` | null 가능 | 재무 범위 원천 사유 |
| 셋업 러너 블록 `entry_state` · `candidate_state` 둘 다 null | 사유 없음 | 러너 후보 행 판독 사유 |
| 종합 전망 가격 기준 미판독 | `READY` 로 답함(검수 G-22) | `PARTIAL` + `PRICE_BASIS_NOT_READ` |

## 2. 데스크가 할 일 (백엔드 반영 뒤)

- 공통 규칙이 들어오면 데스크 가드를 바꾼다. `blankReasonRequired` 를 이름대로 "null 이면 실패"로 하고, `boolOrNull` · `strOrNull` 짝 필드에 사유를 요구한다.
- 표마다 사유 코드가 생기면 `blank.ts` 가 그 코드를 문장으로 옮긴다. 그 자리의 `NO_REASON` 은 사라진다.
- '—'(값 없음 표기, 약 400곳)는 통합 설치 뒤 별도 작업이다(리드 46). 해당 없음(N/A)이 분명한 곳만 '—' 로 남기고 나머지는 사유 문장으로 바꾼다. 위 공통 규칙의 `NOT_APPLICABLE` 코드가 그 구분의 기준이다.
