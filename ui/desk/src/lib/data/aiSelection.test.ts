/** `ui.ai_selection.v1`(후보 장부) · `ui.ai_selection_detail.v1` 가드(DESK-1101 §3-1 · §5-4, P1-2) — 견본, 사유 문장, 묶음 ↔ 판정 일치, 앞세운 셋업, 주소. */
import { describe, expect, it } from 'vitest';
import { fixtureRuntime } from '../fixtures/index';
import type { AiSelectionData, AiSelectionDetail } from './aiSelection';
import { ContractError } from './contracts';
import { parseRuntimeDetail, runtimePath } from './runtime';

type Loose = { data: Record<string, unknown> & { rows: (Record<string, unknown> & { setups: Record<string, unknown>[] })[] } } & Record<string, unknown>;

function raw(): Loose {
  return structuredClone(fixtureRuntime('a', { kind: 'aiSelection', market: 'KR' })) as Loose;
}
const list = (r: unknown) => parseRuntimeDetail('aiSelection', r).data as AiSelectionData;
const detailRaw = () => structuredClone(fixtureRuntime('a', { kind: 'aiSelectionDetail', market: 'KR', symbol: '018670', setup: 'PB_PULL' })) as Loose;
const detail = (r: unknown) => parseRuntimeDetail('aiSelectionDetail', r).data as AiSelectionDetail;

describe('ui.ai_selection.v1', () => {
  it('견본 — 묶음 · 순위 · 확신 · 한 줄 · 관찰 까닭은 서버 값 그대로, 사유 객체는 문장으로', () => {
    const d = list(raw());
    expect(d.session).toBe('2026-11-03');
    expect(d.status).toBe('PARTIAL');
    expect(d.counts).toMatchObject({ all: 6, sa: 3, final: 1, watch: 1, reject: 0, observe: 4, origins: { card: 4, runner: 1, scan: 1 } });
    expect(d.counts.stages).toMatchObject({ ENTRY_WAIT: 1, GATE_REFUSED: 1, HELD: 1, OBSERVE: 3 });
    expect(d.rows.map((r) => r.group)).toEqual(['FINAL', 'WATCH', 'OBSERVE', 'OBSERVE', 'OBSERVE', 'OBSERVE']);
    const top = d.rows[0];
    expect(top.ai).toMatchObject({ grade: 'FINAL', rank: 1, confidence: 'HIGH', one_line: '20일선 지지 재확인, 기관 5일 순매수 전환' });
    expect(top.current?.price).toBe('256000');
    expect(top.entry).toBe('252000');
    expect(top.state).toEqual({ candidate: 'SCENARIO_READY', entry: 'ARMED', terminal: null });
    // 종목 한 행 — 셋업 둘은 행 안, 숫자는 서버가 앞세운 셋업 것.
    expect(top.key).toBe('018670');
    expect(top.setups.map((s) => s.key)).toEqual(['018670|PB_PULL', '018670|PB_BRK']);
    expect(top.lead?.key).toBe('018670|PB_PULL');
    expect(top.stage).toBe('ENTRY_WAIT');
    expect(top.setups[1]).toMatchObject({ stage: 'AI_WATCH', group: 'WATCH' });
    expect(top.reason_line.startsWith('눌림 매수 · 강점 ')).toBe(true);
    // 검색식만 걸린 종목 — 앞세울 셋업 없이 관찰, 까닭 = 서버 wait.
    const scan = d.rows[5];
    expect(scan).toMatchObject({ origin: 'SCAN', lead: null, stage: 'OBSERVE', ai: null, stock_grade: null });
    expect(scan.observe).toEqual({ code: 'SETUP_STOOD_NOT_DISCOVERED', text: scan.wait.text });
    expect(scan.scan).toHaveLength(2);
    // 11-02: 셋업 화면은 대상 코드를 배열로 쓴다 — 그대로 읽고(판정 없음 = 빈 목록), 문자열 하나는 생산자와 다른 모양이라 거부한다.
    expect(scan.scan[0].eligibility).toEqual(['OUTSIDE_RUNNER_UNIVERSE']);
    const empty = raw();
    (empty.data.rows[5] as unknown as { scan: { eligibility: unknown }[] }).scan[0].eligibility = [];
    expect(list(empty).rows[5].scan[0].eligibility).toEqual([]);
    const scalar = raw();
    (scalar.data.rows[5] as unknown as { scan: { eligibility: unknown }[] }).scan[0].eligibility = 'OUTSIDE_RUNNER_UNIVERSE';
    expect(() => list(scalar)).toThrow(ContractError);
    expect(scan.stock_grade_blank_reason).toContain('검색식만');
    expect(d.rows[2]).toMatchObject({ origin: 'RUNNER', stage: 'HELD', setup: null, card_grade: null });
    const timeout = d.rows[3];
    expect(timeout.ai).toBeNull();
    expect(timeout.observe).toEqual({ code: 'AI_TIMEOUT', text: 'AI 검수 시간 초과 — 규칙대로 진행' });
    expect(timeout.state_blank_reason).toBe('러너 후보 기록에 이 시나리오의 후보가 없음');
    // 기준가가 없는 행 — 0 이 아니라 null + 사유.
    const bare = d.rows[4];
    expect(bare.current?.price).toBeNull();
    expect(bare.entry_distance_bp).toBeNull();
    expect(bare.entry_distance_bp_blank_reason).toBe('진입가 또는 기준가가 없어 거리를 잴 수 없음');
    expect(d.market_read?.regime).toBe('RISK_OFF');
    expect(d.market_read?.summary[0].facts[0]).toMatchObject({ label: '외국인 5일 순매수', value: '−1조 2,000억원', source: 'KIS 투자자별' });
  });

  it('시장 판독 — 다섯 항목(서버 순서) · 유리/불리 셋업(이름 없는 코드는 null + 사유) · 옛 답은 빈 목록', () => {
    const read = list(raw()).market_read!;
    expect(Object.keys(read.readings)).toEqual(['direction', 'sentiment', 'risk_perception', 'flows', 'volatility_expectation']);
    expect(read.readings.direction[0].facts.map((f) => f.label)).toEqual(['코스피 추세', '코스피']);
    expect(read.readings.risk_perception).toEqual([]);
    expect(read.readings.flows[0].unresolved).toBe(1);
    expect(read.favored_setups.map((s) => s.setup_name)).toEqual(['눌림 매수 — 지지 띠에서 분할']);
    const unknown = read.disfavored_setups[1];
    expect(unknown).toMatchObject({ setup: 'XX_NEW', setup_name: null, sentence: null });
    expect(unknown.setup_name_blank_reason).toContain('이름 표에 없는');
    const old = raw();
    const mr = old.data.market_read as Record<string, unknown>;
    for (const k of ['direction', 'sentiment', 'risk_perception', 'flows', 'volatility_expectation', 'favored_setups', 'disfavored_setups']) delete mr[k];
    const parsed = list(old).market_read!;
    expect(parsed.readings.direction).toEqual([]);
    expect(parsed.favored_setups).toEqual([]);
  });

  it('묶음과 AI 판정이 어긋나면 계약 불일치(관찰인데 판정 · 판정 묶음인데 판정 없음)', () => {
    const a = raw();
    a.data.rows[3].group = 'WATCH';
    expect(() => list(a)).toThrow(ContractError);
    const b = raw();
    b.data.rows[0].group = 'OBSERVE';
    expect(() => list(b)).toThrow(ContractError);
    const c = raw();
    (c.data.rows[1].setups[0].ai as Record<string, unknown>).grade = 'FINAL';
    expect(() => list(c)).toThrow(ContractError);
    // 규칙 진입 표지는 관찰 묶음에만 — 판정 묶음에 서면 계약 불일치.
    const e = raw();
    (e.data.rows[0] as Record<string, unknown>).rule_entry = true;
    expect(() => list(e)).toThrow(ContractError);
  });

  it('규칙 진입 — 서버 rule_entry 표지 · 수 그대로(옛 답은 아님 · 0)', () => {
    const d = list(raw());
    expect(d.counts.rule_entry).toBe(1);
    expect(d.rows.filter((r) => r.rule_entry).map((r) => r.instrument_id)).toEqual(['005690']);
    expect(d.rows[3].lead?.rule_entry).toBe(true);
    const old = raw();
    delete (old.data.counts as Record<string, unknown>).rule_entry;
    delete (old.data.rows[3] as Record<string, unknown>).rule_entry;
    const o = list(old);
    expect(o.counts.rule_entry).toBe(0);
    expect(o.rows[3].rule_entry).toBe(false);
  });

  it('세션이 없는 답 — 행 없음 · 사유', () => {
    const r = raw();
    Object.assign(r.data, { session: null, session_blank_reason: { code: 'NOT_READY', text: 'AI_NO_SESSION: KR 후보 행이 2026-11-06 이후 세션에 없음' }, run: null, rows: [], counts: { all: 0, sa: 0, final: 0, watch: 0, reject: 0, observe: 0 }, market_read: null, status: 'NONE' });
    const d = list(r);
    expect(d.session).toBeNull();
    expect(d.session_blank_reason).toContain('후보 행이');
    expect(d.rows).toEqual([]);
  });

  it('지난 세션 — 서버가 준 날짜 그대로, 없거나 옛 서버면 null(11-02: 장 마감 뒤 그날 판정 다시 보기)', () => {
    const r = raw();
    r.data.previous_session = '2026-11-02';
    expect(list(r).previous_session).toBe('2026-11-02');
    const none = raw();
    delete none.data.previous_session;
    expect(list(none).previous_session).toBeNull();
    const bad = raw();
    bad.data.previous_session = 20261102;
    expect(() => list(bad)).toThrow(ContractError);
  });

  it('목록 · AI 판정 · ATR 거리 — 서버 값 그대로, 목록 밖은 null + 까닭, 옛 서버(칸 없음)는 null', () => {
    const d = list(raw());
    expect(d.counts.lists).toEqual({ candidate: 2, watchlist: 1 });
    expect(d.rows[0]).toMatchObject({ list: 'CANDIDATE', ai_verdict: 'FINAL', entry_distance_atr_milli: 667, atr: '6000', atr_day: '2026-10-31' });
    expect(d.rows[3]).toMatchObject({ list: null, ai_verdict: 'RULE', entry_distance_atr_milli: null });
    expect(d.rows[3].list_blank_reason).toContain('자동매매 대상 밖');
    expect(d.rows[3].entry_distance_atr_milli_blank_reason).toContain('ATR');
    const old = raw();
    for (const r of old.data.rows as Record<string, unknown>[]) {
      delete r.list;
      delete r.ai_verdict;
      delete r.entry_distance_atr_milli;
    }
    delete (old.data.counts as Record<string, unknown>).lists;
    const o = list(old);
    expect(o.rows.every((r) => r.list === null && r.ai_verdict === null && r.entry_distance_atr_milli === null)).toBe(true);
    expect(o.counts.lists).toEqual({ candidate: 0, watchlist: 0 });
    const bad = raw();
    (bad.data.rows[0] as Record<string, unknown>).list = 'OBSERVE';
    expect(() => list(bad)).toThrow(ContractError);
    const frac = raw();
    (frac.data.rows[0] as Record<string, unknown>).entry_distance_atr_milli = 0.5;
    expect(() => list(frac)).toThrow(ContractError);
  });

  it('다음 세션 — 서버가 준 날짜 그대로, 없거나 옛 서버면 null(11-03: 장 마감 뒤에도 오늘 세션, 다음 세션 준비는 링크)', () => {
    const r = raw();
    r.data.next_session = '2026-11-04';
    expect(list(r).next_session).toBe('2026-11-04');
    const none = raw();
    delete none.data.next_session;
    expect(list(none).next_session).toBeNull();
    const bad = raw();
    bad.data.next_session = 20261104;
    expect(() => list(bad)).toThrow(ContractError);
  });

  it('주소 — 시장(· 세션) · 한 후보(종목 = 러너 종목 id, 셋업 코드)', () => {
    expect(runtimePath({ kind: 'aiSelection', market: 'KR' })).toBe('/api/v1/ai/selection?market=KR');
    expect(runtimePath({ kind: 'aiSelection', market: 'US', session: '2026-11-02' })).toBe('/api/v1/ai/selection?market=US&session=2026-11-02');
    expect(runtimePath({ kind: 'aiSelection', market: 'KR', symbol: '005930' })).toBe('/api/v1/ai/selection?market=KR&symbol=005930');
    expect(runtimePath({ kind: 'aiSelection', market: 'KR', stages: ['ENTRY_WAIT', 'SIGNAL'] })).toBe('/api/v1/ai/selection?market=KR&stage=ENTRY_WAIT%2CSIGNAL');
    expect(runtimePath({ kind: 'aiSelectionDetail', market: 'KR', symbol: '018670', setup: 'PB_PULL' })).toBe('/api/v1/ai/selection/detail?market=KR&symbol=018670&setup=PB_PULL');
  });
});

describe('ui.ai_selection_detail.v1 — O-17b 실적 한 줄', () => {
  it('서버 말 그대로(두 시장 같은 줄) · 나쁜 예상 표지 · 옛 서버는 null', () => {
    const raw = detailRaw();
    (raw.data.review as Record<string, unknown>).earnings = {
      line: '실적 D-2 · 예상 하회 · 반응 하락 · 확신 중간 (근거 ERN-NEXT) → 진입 보류',
      window: 'earnings=IN_WINDOW date=2026-11-05',
      view: { expect: 'MISS', reaction: 'DOWN', confidence: 'MID', reasons: ['ERN-NEXT'], bad: true },
    };
    const e = detail(raw).review!.earnings!;
    expect(e.line).toBe('실적 D-2 · 예상 하회 · 반응 하락 · 확신 중간 (근거 ERN-NEXT) → 진입 보류');
    expect(e.bad).toBe(true);
    const none = detailRaw();
    (none.data.review as Record<string, unknown>).earnings = {
      line: null,
      line_blank_reason: { code: 'NOT_APPLICABLE', text: '실적 발표가 진입 창 밖이고 AI 실적 판단도 없음' },
      window: 'earnings=CLEAR next=none',
      view: null,
    };
    const n = detail(none).review!.earnings!;
    expect(n.line).toBeNull();
    expect(n.line_blank).toBe('실적 발표가 진입 창 밖이고 AI 실적 판단도 없음');
    expect(n.bad).toBeNull();
    expect(detail(detailRaw()).review!.earnings).toBeNull();
  });
});

describe('ui.ai_selection_detail.v1', () => {
  it('견본 — 문장 묶음 · 근거 · 일정 위험 · 시나리오 전/후 · 세 등급', () => {
    const d = detail(detailRaw());
    expect(d.row.key).toBe('018670');
    expect(d.setup.key).toBe('018670|PB_PULL');
    const rv = d.review!;
    expect(rv.grade).toBe('FINAL');
    expect(rv.sections.thesis[0].facts).toHaveLength(2);
    expect(rv.sections.thesis[0].facts[1].item).toBe('earn_growth');
    expect(rv.sections.bot_view[0].facts[0].code).toEqual({ kind: 'SETUP', code: 'PB_PULL', codes: [] });
    expect(rv.sections.bear_case[0].unresolved).toBe(1);
    expect(rv.sections.catalysts).toEqual([]);
    expect(rv.event_risk[0]).toMatchObject({ kind: 'EARNINGS', days_to_event: 9 });
    expect(rv.inputs_unread).toBe(1);
    // 시나리오 전 · 후 = 배치의 조정 검사 그대로(데스크는 메뉴 id 를 풀지 않는다).
    const sc = d.scenario;
    expect(sc.before).toMatchObject({ entry: '252000', targets: ['268000'], ladder: ['247000'] });
    expect(sc.after).toEqual({ entry: '252000', invalidation: '241000', stop: '228500', targets: ['268000', '285000'] });
    expect(sc.changed).toEqual(['stop', 'targets']);
    expect(sc.valid).toBe(false);
    expect(sc.failures).toEqual([{ code: 'X_ROOM', text: '진입−무효선 11,000 < 1.00 ATR (12,000)' }]);
    expect(sc.risk_pct).toBeCloseTo(9.3254, 3);
    expect(sc.applied).toBe(false);
    expect(sc.applied_text).toBe('공장 규칙 검사를 통과하지 못해 적용하지 않음 — 시나리오 수치 그대로');
    expect(d.row.candidate_id).toBe('018670:S06@1.6.0:D1_SETUP_C1_PULL_T4:DAYS:1');
    expect(d.grades.stock).toMatchObject({ grade: 'S', from: 'ROW', score_ppm: 860000, coverage_ppm: 920000 });
    expect(d.grades.card.measures.map((m) => m.item)).toEqual(['earn_growth', 'rvol_tod', 'trend_sma50_slope_pct']);
  });

  it('낮춘 판정 — 서버 demotion 그대로(D8 조정 무효 = 서버 말 · 깨진 검사, PM 강등과 구분), 옛 서버는 null', () => {
    const r = detailRaw();
    const review = r.data.review as Record<string, unknown>;
    Object.assign(review, {
      grade: 'WATCH',
      reviewed_grade: 'FINAL',
      demoted_by_pm: false,
      demotion: { by: 'AI_ADJUST_INVALID', label: 'AI 조정 무효로 관심', failures: [{ code: 'X_ROOM', text: '진입−무효선 750 < 1.00 ATR (1,786)' }] },
    });
    const rv = detail(r).review!;
    expect(rv.demoted_by_pm).toBe(false);
    expect(rv.demotion).toEqual({ by: 'AI_ADJUST_INVALID', label: 'AI 조정 무효로 관심', failures: [{ code: 'X_ROOM', text: '진입−무효선 750 < 1.00 ATR (1,786)' }] });
    expect(detail(detailRaw()).review!.demotion).toBeNull();
  });

  it('검수가 없는 후보 — review null + 사유, 조정 없음', () => {
    const r = detailRaw();
    Object.assign(r.data, { review: null, review_blank_reason: { code: 'NOT_APPLICABLE', text: 'AI 검수 시간 초과 — 규칙대로 진행' } });
    (r.data.scenario as Record<string, unknown>).after = null;
    (r.data.scenario as Record<string, unknown>).after_blank_reason = { code: 'NOT_APPLICABLE', text: 'AI 검수가 없어 조정도 없음 — 시나리오 그대로' };
    const d = detail(r);
    expect(d.review).toBeNull();
    expect(d.review_blank_reason).toBe('AI 검수 시간 초과 — 규칙대로 진행');
    expect(d.scenario.after).toBeNull();
    expect(d.scenario.after_blank_reason).toContain('조정도 없음');
  });
});
