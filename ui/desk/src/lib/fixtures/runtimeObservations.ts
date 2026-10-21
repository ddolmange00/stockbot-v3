/**
 * `ui.runtime_observations.v1` 견본 — Rust 표면(`surface_http/runtime/observations.rs`)의 답 모양 그대로(손으로 쓴 견본).
 * Rust 골든(`tests/fixtures/runtime/golden/runtime_observations_*.json`)이 생기면 그 파일로 바꾼다 — 그 전까지 값 모양은
 * `observations.rs` 단위 테스트(`a_written_day_answers_now_recent_and_the_recorders_counts`)가 고정한다.
 * 국장 = 추가 매수 차단 1 · 에스컬레이션 없음(러너가 "없음"을 적음) · 유니버스 제외 2 · 건너뛴 초안 1 · 기록기 실패 1회 회복.
 * 미장 = 러너가 아직 집합을 적지 않음(null — 모름).
 */
const row = (o: Record<string, unknown>) => ({
  at: '2026-10-12T00:30:00.000000Z',
  tick_seq: 412,
  kind: 'UNIVERSE_EXCLUDED',
  market: 'KR',
  session: '2026-10-12',
  account: null,
  instrument: null,
  name: null,
  subject: null,
  codes: null,
  detail: null,
  ...o,
});

const kr = {
  market: 'KR',
  session: '2026-10-12',
  now: {
    add_blocks: [
      row({ kind: 'ADD_BLOCK', account: 'KR-PAPER-1', instrument: '000660', name: 'SK하이닉스', codes: ['DISCLOSURE_BLOCK'], detail: 'DISCLOSURE_BLOCK: 유상증자 결정 in dart (A11)' }),
    ],
    escalations: [],
    universe_excluded: [
      row({ instrument: '005930', name: '삼성전자', subject: 'S04_SWING_BREAKOUT', codes: ['BELOW_LIQUIDITY'], detail: '20일 평균 거래대금 하한 미달' }),
      row({ at: '2026-10-12T00:25:00.000000Z', instrument: '035720', name: '카카오', subject: 'S04_SWING_BREAKOUT', codes: ['DESIGNATED'], detail: '투자주의 지정' }),
    ],
    skipped_drafts: [
      row({ kind: 'SKIPPED_DRAFT', instrument: '000270', name: '기아', subject: 'cand:KR:000270:1', codes: ['NO_CAPITAL'], detail: '계좌 여력 없음' }),
    ],
    focus: [],
    accounts: [],
    refusals: [],
    floors: [
      row({ kind: 'KR_LIQUIDITY_FLOOR', codes: ['MONTH_ANCHOR_PERCENTILE'], detail: '{"latest":"2026-10-08","rule":"MONTH_ANCHOR_PERCENTILE"}' }),
    ],
  },
  recent: [
    row({ kind: 'ADD_BLOCK', account: 'KR-PAPER-1', instrument: '000660', name: 'SK하이닉스', codes: ['DISCLOSURE_BLOCK'], detail: 'DISCLOSURE_BLOCK: 유상증자 결정 in dart (A11)' }),
    row({ instrument: '005930', name: '삼성전자', subject: 'S04_SWING_BREAKOUT', codes: ['BELOW_LIQUIDITY'], detail: '20일 평균 거래대금 하한 미달' }),
  ],
  recorder: { at: '2026-10-12T00:20:00.000000Z', counts: { failing: false, failures: 1, lost_rows: 3, last_error: 'runner_observations: 액세스가 거부되었습니다', removed_files: 0, remove_failures: 0 } },
  read: { files: 2, truncated: 1, unreadable: [] },
  blank_reason: null,
};

const us = {
  market: 'US',
  session: null,
  now: { add_blocks: null, escalations: null, universe_excluded: [], skipped_drafts: [], focus: [], accounts: [], refusals: [], floors: [] },
  recent: [],
  recorder: null,
  read: { files: 1, truncated: 0, unreadable: [] },
  blank_reason: null,
};

export const RUNTIME_OBSERVATIONS = {
  kr: { data: kr, files: [] },
  us: { data: us, files: [] },
};
