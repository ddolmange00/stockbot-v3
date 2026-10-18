/**
 * `ui.setup_performance.v1` 견본 — Rust 표면(`surface_http/runtime/setup_performance.rs`)의 답 모양 그대로(손으로 쓴 견본). Rust 골든이
 * 생기면 그 파일로 바꾼다 — 그 전까지 행 모양은 `setup_performance.rs` 단위 테스트가 고정한다.
 * 국장 = Shadow 계좌 하나(셋업 쌍 행 하나 — 표본 부족 · 검출기 행 하나 — 1R 없음), 미장 = 계좌 없음. 선정력은 두 시장 모두 계약 공백.
 */
const method = {
  measure: 'S1',
  control: 'VOL_MATCHED_RANDOM',
  text: '셋업 쌍이 고른 종목과, 같은 결정일·같은 ATR% 10분위에서 뽑은 무작위 종목(변동성 짝 대조) 중 어느 쪽이 다음 날 시가에서 +10 % 를 −10 % 보다 먼저 닿는지(20세션)의 차 — 진입·관리는 재지 않음',
  research: { document: 'docs/research/2026-10-12-selection-audit/RESULTS.md', script: 'scripts/research/s1_selection.py', markets: ['KR'], run: '2026-10-12' },
};
const gaps = [
  { field: 'selection_power', code: 'SELECTION_POWER_CONTRACT', reason: '검색식 선정력 — 측정 결과 계약 없음', owed_by: 'S1 측정이 연구 산출물로만 있음' },
  { field: 'daily_path_figures', code: 'DAILY_PATH_FIGURES', reason: '최대 역행 · 청산 효율 — 일봉 범위로 잰 상한 추정이라 성과판에 싣지 않음(복기·검증 귀속 표에 있음)', owed_by: '분봉 경로 생산자 없음' },
];
const powerReason = { code: 'NOT_READY', text: '검색식 선정력 — 측정 결과 계약 없음 — 변동성 짝 무작위 대비 선정력(S1)은 연구 실행으로만 있고 서버가 읽을 계약 산출물이 없음(gaps SELECTION_POWER_CONTRACT)', have: null, need: null, unit: null };

const perf = (closed: number, wins: number, losses: number, r: Record<string, unknown> | null, rWhy: string | null) => ({
  closed,
  eligible: closed,
  excluded: { HUMAN: 0, UNKNOWN: 0 },
  wins,
  losses,
  breakeven: closed - wins - losses,
  win_rate_bp: closed ? Math.trunc((wins * 10000) / closed) : null,
  r,
  r_blank_reason: rWhy,
  money: [{ currency: 'KRW', trades: closed, net: '84200', fees: '3100', gross_before_fees: '87300', gross_profit: '120000', gross_loss: '-32700', profit_factor_bp: 36697, profit_factor_blank_reason: null, max_drawdown: '-32700', slippage: null, basis: '체결가 · 수수료 · 세금' }],
  holding: { n: closed, median_sessions: 3, max_sessions: 6 },
  evidence_label: 'SHADOW',
});
const gate = (n: number) => ({ code: 'POSITIVE_EXPECTANCY', rule: 'review-verdict.1', severity: 'INFO', status: 'INSUFFICIENT_SAMPLE', sample: 'R_CLOSED', n, required: 20, metric: 'mean_r_bp', value_bp: null, threshold_bp: 0, text: `표본 부족 ${n}/20` });

const kr = {
  market: 'KR',
  period: { code: 'ALL', dates: [{ market: 'KR', from: '2026-09-28', to: '2026-10-16' }], basis: '체결 시각 기준' },
  selection_power: null,
  selection_power_blank_reason: powerReason,
  selection_power_method: method,
  fills: {
    basis: '실체결 원장 — 러너 계좌마다 체결·청산된 로트(Shadow · 모의 · 실거래 따로). 일봉 하네스 R 이 아님',
    r_basis: '로트의 고정 초기 1R 대비, 수수료 · 세금 뺌',
    sample_gate: { required: 20, rule: 'review-verdict.1' },
    accounts: [
      {
        account_id: 'KR-SHADOW-1',
        venue: 'SHADOW',
        currency: 'KRW',
        open_lots: 1,
        closed_lots: 4,
        total: null,
        total_blank_reason: { code: 'UNJUDGEABLE', text: '이 계좌의 시장 합계 묶음이 없음', input: '리뷰 귀속 커널 합계', quality: '없음' },
        rows: [
          {
            path: { kind: 'SETUP', code: 'C3_SMA50_FIRST_TOUCH_T4', basis: 'STRUCTURAL_SCOPE', blank_reason: null },
            setup: 'C3_SMA50_FIRST_TOUCH',
            timing: 'T4',
            packages: ['kr_swing_v1'],
            performance: perf(3, 2, 1, { n: 3, mean_bp: 4200, median_bp: 3800, avg_win_bp: 8100, avg_loss_bp: -3600, profit_factor_bp: 45000, profit_factor_blank_reason: null, max_drawdown_bp: -3600 }, null),
            verdicts: [gate(3)],
            sample: { eligible: 3, required: 20 },
          },
          {
            path: { kind: 'DETECTOR', code: 'box_breakout', basis: 'S04_DETECTOR', blank_reason: null },
            setup: null,
            setup_blank_reason: { code: 'NOT_APPLICABLE', text: '셋업 쌍이 아닌 진입 경로(검출기·발굴 축·경로 기록 없음) — 셋업·타이밍 없음' },
            timing: null,
            timing_blank_reason: { code: 'NOT_APPLICABLE', text: '셋업 쌍이 아닌 진입 경로(검출기·발굴 축·경로 기록 없음) — 셋업·타이밍 없음' },
            packages: [],
            performance: perf(1, 0, 1, null, '1R 이 없는 로트 — 순 R 을 셈하지 않음'),
            verdicts: [gate(0)],
            sample: { eligible: 0, required: 20 },
          },
        ],
      },
    ],
  },
  bars: [{ market: 'KR', status: 'OK', instruments: 2, with_bars: 2, missing: [], blank_reason: null }],
  gaps,
  row_defects: [],
  blank_reason: null,
};

const us = {
  ...kr,
  market: 'US',
  period: { code: 'ALL', dates: [{ market: 'US', from: null, to: null }], basis: '체결 시각 기준' },
  fills: { ...kr.fills, accounts: [], accounts_blank_reason: '미장 계좌가 열린 러너 배포 없음 — 실체결 원장 없음' },
  bars: [{ market: 'US', status: 'NOT_NEEDED', instruments: 0, with_bars: 0, missing: [], blank_reason: null }],
};

export const SETUP_PERFORMANCE = {
  kr: { data: kr, files: [] },
  us: { data: us, files: [] },
};
