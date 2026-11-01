/**
 * AI 관문 성과 · AI 선정 사용액 견본(손으로 쓴 것 — `ui.ai_measure.v1` · `ui.ai_spend.v1`, 생산자 `surface_http/runtime/ai_measure.rs` ·
 * `ai_spend.rs` 시험과 같은 모양). 값은 화면 모양을 보이기 위한 예시이고 실제 측정이 아니다. 사유는 서버처럼 `{code, text}` 객체로 둔다
 * (입구에서 문장으로 바뀐다).
 */
const reason = (code: string, text: string) => ({ code, text });

type Stats = Record<string, unknown>;

/** 시나리오 통계 — 진입한 것이 없으면 비율 · R 은 null + 사유. */
function scenario(n: number, filled: number, stops: number, targets: number, exitR: number | null, why: string | null = null): Stats {
  const open = filled - stops - targets;
  const base: Stats = {
    n,
    filled,
    fill_rate: n > 0 ? filled / n : null,
    stops,
    ambiguous: stops > 0 ? 1 : 0,
    targets,
    open,
    stop_rate: filled > 0 ? stops / filled : null,
    target_rate: filled > 0 ? targets / filled : null,
    exit_r_mean: exitR,
    mfe_r_mean: filled > 0 ? 1.2 : null,
    mae_r_mean: filled > 0 ? -0.7 : null,
  };
  if (filled === 0) {
    const r = reason(n === 0 ? 'NOT_READY' : 'NOT_APPLICABLE', why ?? `측정한 ${n}건 모두 창 안에서 진입가에 닿지 않음 — 손절·목표·R 은 진입한 것만 셈`);
    for (const k of ['fill_rate', 'stop_rate', 'target_rate', 'exit_r_mean', 'mfe_r_mean', 'mae_r_mean']) if (base[k] === null) base[`${k}_blank_reason`] = r;
  }
  return base;
}

function cell(group: string, n: number, sessions: number, excess: number | null, s: Stats, pending = 0): Stats {
  const measured = n > 0;
  const c: Stats = {
    group,
    n,
    sessions,
    symbols: n,
    sample: n === 0 ? 'NONE' : n < 30 || sessions < 5 ? 'SMALL' : 'OK',
    not_measured: pending > 0 ? { PENDING: pending } : {},
    excess_n: measured ? n : 0,
    excess_mean: measured ? excess : null,
    excess_median: measured && excess !== null ? excess - 0.4 : null,
    ret_mean: measured && excess !== null ? excess + 0.9 : null,
    bench_mean: measured ? 0.9 : null,
    cost_mean: measured ? 0.31 : null,
    mfe_pct_mean: measured ? 5.6 : null,
    mae_pct_mean: measured ? -3.1 : null,
    scenario: s,
    scenario_not_measured: {},
  };
  if (!measured) {
    const r = reason('NOT_READY', pending > 0 ? `10세션 창이 아직 끝나지 않음 — 기다리는 관측 ${pending}건` : '이 묶음에 측정된 관측 없음');
    for (const k of ['excess_mean', 'excess_median', 'ret_mean', 'bench_mean', 'cost_mean', 'mfe_pct_mean', 'mae_pct_mean']) c[`${k}_blank_reason`] = r;
  }
  return c;
}

const none = (pending: number) => scenario(0, 0, 0, 0, null, `10세션 창이 아직 끝나지 않음 — 기다리는 관측 ${pending}건`);

const head = {
  benchmark: 'KOSPI',
  cost_basis: 'KR 레거시 측정비용(size-aware)',
  last_session: '2026-11-13',
  sessions: 9,
  first_session: '2026-11-03',
  latest_session: '2026-11-13',
  files_unreadable: [],
  store: 'OK',
  store_detail: null,
  store_detail_blank_reason: reason('NOT_APPLICABLE', '저장소를 정상으로 읽음'),
  verdicts: 214,
  decided_after_open: 2,
  not_reviewed: { AI_TIMEOUT: 3, AI_BUDGET_EXHAUSTED: 1 },
  reviews_unread: 0,
};

export const AI_MEASURE_KR = {
  data: {
    market: 'KR',
    status: 'READY',
    blank_reason: null,
    rule: 'ai-measure.2026-11-01.1',
    returns_basis: 'GROSS_BEFORE_COSTS',
    small_sample_n: 30,
    small_sample_sessions: 5,
    horizons_measured: [3, 5, 10],
    computed_at: '2026-11-13T10:20:00.000000Z',
    head,
    horizons: [
      {
        horizon: 3,
        groups: [cell('FINAL', 41, 8, 1.84, scenario(41, 29, 9, 11, 0.21)), cell('WATCH', 63, 8, 0.37, scenario(63, 40, 15, 9, -0.12)), cell('REJECT', 86, 8, -0.52, scenario(86, 51, 24, 8, -0.33))],
        final_minus_rest: 2.04,
        counterfactual: { n: 17, sessions: 6, sample: 'SMALL', before: scenario(17, 13, 6, 3, -0.18), after: scenario(17, 12, 3, 4, 0.27), groups: { FINAL: 11, WATCH: 6 } },
      },
      {
        horizon: 5,
        groups: [cell('FINAL', 33, 6, 2.6, scenario(33, 25, 8, 12, 0.44)), cell('WATCH', 51, 6, 0.21, scenario(51, 34, 14, 10, -0.05)), cell('REJECT', 70, 6, -1.1, scenario(70, 44, 23, 9, -0.41))],
        final_minus_rest: 3.11,
        counterfactual: { n: 13, sessions: 5, sample: 'SMALL', before: scenario(13, 10, 5, 3, -0.21), after: scenario(13, 9, 2, 4, 0.38), groups: { FINAL: 8, WATCH: 5 } },
      },
      {
        horizon: 10,
        groups: [cell('FINAL', 0, 0, null, none(41), 41), cell('WATCH', 0, 0, null, none(63), 63), cell('REJECT', 0, 0, null, none(86), 86)],
        final_minus_rest: null,
        final_minus_rest_blank_reason: reason('NOT_READY', '최종 후보와 관심 · 제외 양쪽에 기준 지수 대비 측정이 있어야 함'),
        counterfactual: {
          n: 0,
          sessions: 0,
          sample: 'NONE',
          before: scenario(0, 0, 0, 0, null, 'AI 가 시나리오를 바꿨고 그 조정이 검증을 통과한 관측이 아직 없음'),
          after: scenario(0, 0, 0, 0, null, 'AI 가 시나리오를 바꿨고 그 조정이 검증을 통과한 관측이 아직 없음'),
          groups: {},
        },
      },
    ],
  },
  files: [{ name: 'ai_selection_outcome', path: 'data/lake/analysis/ai_selection_outcome/market=KR', status: 'OK', blank_reason: null }],
};

const notRun = reason('NOT_READY', 'US AI 선정 측정이 아직 돌지 않음 — 예약 작업 STOCK Data ai_measure US(stock-analysis ai-measure) 기록 없음');

export const AI_MEASURE_US = {
  data: {
    market: 'US',
    status: 'NOT_RUN',
    blank_reason: notRun,
    rule: 'ai-measure.2026-11-01.1',
    returns_basis: 'GROSS_BEFORE_COSTS',
    small_sample_n: 30,
    small_sample_sessions: 5,
    horizons_measured: [3, 5, 10],
    computed_at: null,
    computed_at_blank_reason: notRun,
    head: null,
    head_blank_reason: notRun,
    horizons: null,
    horizons_blank_reason: notRun,
  },
  files: [{ name: 'ai_selection_outcome', path: 'data/lake/analysis/ai_selection_outcome/market=US', status: 'MISSING', blank_reason: notRun.text }],
};

export const AI_SPEND = {
  data: {
    day_kst: '2026-11-13',
    month_kst: '2026-11',
    selection_today_usd: 4.12,
    selection_today_calls: 61,
    daily_cap_usd: 10,
    day_status: 'OK',
    month_usd: 38.7,
    month_calls: 702,
    monthly_cap_usd: 200,
    month_status: 'OK',
    month_scope: 'ALL_CALLS',
    runs: [
      {
        market: 'KR',
        last: { status: 'PARTIAL', session: '2026-11-14', started_at: '2026-11-13T12:30:00.000000Z', finished_at: '2026-11-13T12:42:10.000000Z', eligible: 38, reviewed: 21, reused: 14, missing: 3 },
        running: null,
        running_blank_reason: reason('NOT_APPLICABLE', 'KR 지금 도는 AI 선정 없음'),
      },
      {
        market: 'US',
        last: null,
        last_blank_reason: reason('NOT_READY', 'US AI 선정이 끝까지 돈 기록 없음'),
        running: {
          status: 'RUNNING',
          session: '2026-11-13',
          started_at: '2026-11-13T12:58:00.000000Z',
          finished_at: null,
          finished_at_blank_reason: reason('NOT_READY', 'AI 선정이 도는 중'),
          eligible: null,
          eligible_blank_reason: reason('NOT_READY', '도는 중이라 실행 요약이 아직 없음'),
          reviewed: null,
          reviewed_blank_reason: reason('NOT_READY', '도는 중이라 실행 요약이 아직 없음'),
          reused: null,
          reused_blank_reason: reason('NOT_READY', '도는 중이라 실행 요약이 아직 없음'),
          missing: null,
          missing_blank_reason: reason('NOT_READY', '도는 중이라 실행 요약이 아직 없음'),
          stalled: false,
        },
      },
    ],
  },
  files: [
    { name: 'ai_selection_config', path: 'config/ai_selection.v1.json', status: 'OK', blank_reason: null },
    { name: 'report_usage', path: 'data/state/report_requests.sqlite', status: 'OK', blank_reason: null },
    { name: 'ai_selection_store', path: 'data/state/ai_selection.sqlite', status: 'OK', blank_reason: null },
  ],
};
