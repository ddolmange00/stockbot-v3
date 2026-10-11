/**
 * `ui.runtime_gates.v1` 견본 — Rust 표면(`surface_http/runtime/gates.rs`)의 답 모양 그대로(손으로 쓴 견본). Rust 골든이 생기면 그 파일로
 * 바꾼다 — 그 전까지 값 모양은 `gates.rs` 단위 테스트(`the_preview_now_is_the_runners_rows_for_the_market`)와
 * `gate_preview.rs` 의 `detail()` 시험이 고정한다.
 * 국장 = 대기 후보 셋: 삼성전자(자동매매 골든의 대기 후보) 게이트 3 브로커 진실 없음 · SK하이닉스 통과(중재 전 33주, 사다리 3단) ·
 * 카카오 미리보기 안 됨(재기동 뒤 대기 판단 없음). 미장 = 읽은 기간에 기준 기록 없음(null — 모름).
 */
const kr = {
  market: 'KR',
  preview: {
    baseline_at: '2026-10-12T00:00:05.000000Z',
    written_at: '2026-10-12T00:31:15.000000Z',
    every_s: 15,
    refresh_s: 600,
    counts: { by_verdict: { NOT_PREVIEWED: 1, PASS: 1, REFUSED: 1 }, by_gate: { '3': 1 } },
    items: [
      {
        candidate_id: 'KR:005930:W01@1.0.0:base-1:DAYS:1',
        account: 'KR-SHADOW-1',
        instrument: 'KR:005930',
        symbol: '005930',
        name: '삼성전자',
        at: '2026-10-12T00:31:15.000000Z',
        verdict: 'REFUSED',
        codes: ['GATE_3', 'SAFETY_DENY', 'TRUTH_MISSING'],
        detail: {
          outcome: 'REFUSED',
          gate: '3',
          reason: 'SAFETY_DENY',
          quality: 'HEALTHY',
          condition: 'TRUTH_MISSING: broker truth of KR:005930 is not MATCHED and valid at 1791768675000000000 (no answer on record)',
          source_decided_at: '2026-10-12T00:31:00.000000Z',
        },
      },
      {
        candidate_id: 'KR:000660:S03S_SWING_PULLBACK_BUY@1.0.0:D1_SETUP_C4_SUPPORT_ZONE_T4:DAYS:1',
        account: 'KR-SHADOW-1',
        instrument: 'KR:000660',
        symbol: '000660',
        name: 'SK하이닉스',
        at: '2026-10-12T00:25:00.000000Z',
        verdict: 'PASS',
        codes: ['PASS'],
        detail: {
          outcome: 'PASS',
          qty: 33,
          limit: '199000',
          sector: 'SEMICONDUCTOR',
          budget_1r: '100000',
          final_mult_ppm: 850000,
          axes_ppm: [
            { axis: 'regime_mult', ppm: '1000000' },
            { axis: 'vol_mult', ppm: '850000' },
          ],
          fee_budget: '1640',
          requested: '6568640',
          exposure: '6567000',
          loss: '297000',
          adv_cap_qty: 41000,
          unobserved: [],
          ladder_tranches: 3,
          source_decided_at: '2026-10-12T00:24:45.000000Z',
        },
      },
      {
        candidate_id: 'KR:035720:S03S_SWING_PULLBACK_BUY@1.0.0:D1_SETUP_C4_SUPPORT_ZONE_T4:DAYS:1',
        account: 'KR-SHADOW-1',
        instrument: 'KR:035720',
        symbol: '035720',
        name: '카카오',
        at: '2026-10-12T00:00:05.000000Z',
        verdict: 'NOT_PREVIEWED',
        codes: ['NOT_PREVIEWED', 'NO_WAITING_DECISION'],
        detail: {
          outcome: 'NOT_PREVIEWED',
          code: 'NO_WAITING_DECISION',
          why: 'no decision of this process waited for the candidate yet (a restart keeps none until its next one)',
          source_decided_at: null,
        },
      },
    ],
  },
  recorder: null,
  read: { files: 1, truncated: 0, unreadable: [] },
  blank_reason: null,
};

const us = {
  market: 'US',
  preview: null,
  recorder: null,
  read: { files: 1, truncated: 0, unreadable: [] },
  blank_reason: '읽은 기간에 게이트 미리보기 기준 기록 없음 — 러너가 미리보기를 아직 쓰지 않았거나 꺼져 있음',
};

export const RUNTIME_GATES = {
  kr: { data: kr, files: [] },
  us: { data: us, files: [] },
};
