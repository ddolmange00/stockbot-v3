/**
 * 셋업 겹침(STR-31 §6) — 서버 점을 봉 번호로 옮기기만 하는가(보이는 봉 밖은 그리지 않음), E/X/H 이름표, 흐리게 그릴 상태,
 * 범례 글(코드 = 용어집 말, 러너 연결), 지표 창·범례 줄.
 */
import { describe, expect, it } from 'vitest';
import type { Bar, ChartOverlays } from '../../data/instrument';
import { SETUP_PIVOT_LABELS, parseSetupOverlay } from '../../data/setups';
import { SETUP_OVERLAY_KR } from '../../fixtures/setups';
import { term } from '../../glossary';
import { INDICATORS, legendRows } from './chartLegend';
import { differs, dimmed, eligibilityText, excludedBy, excludedLabel, faded, focusIn, focused, gateNote, itemKey, runnerLevels, runnerNote, setupDraws, setupLegend, setupName, unjudgedText } from './setups';

const bar = (date: string): Bar => ({ date, open: '270000', high: '271000', low: '269000', close: '270000', volume: 0, turnover: null, quality: 'HEALTHY' });
const bars = ['2026-08-27', '2026-08-28', '2026-08-31', '2026-09-01', '2026-09-02'].map(bar);
const ov = () => parseSetupOverlay(structuredClone(SETUP_OVERLAY_KR), 'ov')!;

describe('setupDraws', () => {
  it('보이는 봉에 양 끝이 있는 선·상자·피벗만 봉 번호로 — 창 밖 셋업은 그리지 않는다', () => {
    const d = setupDraws(ov(), bars);
    expect(d.lines.map((l) => [l.item.setup, l.role, l.from.index, l.to.index])).toEqual([
      ['A2_BOX_BREAKOUT', 'ENTRY', 1, 4],
      ['A2_BOX_BREAKOUT', 'INVALIDATION', 1, 4],
      ['A2_BOX_BREAKOUT', 'HARD_STOP', 1, 4],
      ['C4_SUPPORT_ZONE', 'ENTRY', 0, 3],
    ]);
    expect(d.boxes.map((b) => [b.item.setup, b.role, b.from, b.to, b.lo, b.hi])).toEqual([
      ['A2_BOX_BREAKOUT', 'BOX', 0, 3, 268500, 276000],
      ['C4_SUPPORT_ZONE', 'ZONE', 0, 3, 269000, 271000],
    ]);
    // 피벗 이름표는 서버 코드 → 용어집 말
    expect(d.pivots).toEqual([expect.objectContaining({ index: 0, price: 269000, label: '스윙 저점' })]);
    expect(d.pivots[0].item.setup).toBe('C4_SUPPORT_ZONE');
  });

  it('E/X/H 선만 이름표, 무효·만료는 흐리게', () => {
    const d = setupDraws(ov(), bars);
    expect(d.lines.slice(0, 3).map((l) => l.label)).toEqual(['E 277,000', 'X 268,000', 'H 263,500']);
    const items = ov().items!;
    expect(items.map(faded)).toEqual([false, true, true]);
  });

  it('겹침이 없거나 봉이 없으면 아무것도 그리지 않는다', () => {
    expect(setupDraws(null, bars)).toEqual({ boxes: [], lines: [], pivots: [] });
    expect(setupDraws(ov(), [])).toEqual({ boxes: [], lines: [], pivots: [] });
  });
});

describe('범례 · 이름', () => {
  it('코드는 용어집 말로(말줄임 없음) — 셋업(타이밍) · 상태 · E/X/H · 거리 · 형성 · 러너', () => {
    const [a2, c4, a7] = ov().items!;
    expect(setupName(a2)).toBe('박스 돌파(장중 진입선 돌파)');
    expect(setupLegend(a2)).toBe(
      '박스 돌파(장중 진입선 돌파) · 성립 중 — 마지막 봉까지 셋업 유지 · E 277,000 X 268,000 H 263,500 · 진입선까지 0.17 ATR · 형성 2026-08-28 · 러너 보유 후보 · 진입 감시',
    );
    expect(setupLegend(c4)).toContain('지지존 분할 매수(진입선 지정가 대기) · 러너 관문 제외 · 거래소 지정 종목 · 무효 — 대기 중 무효선 아래 마감 또는 하드 손절 닿음');
    expect(setupLegend(c4)).toContain('형성 2026-08-27(시작은 창 밖)');
    expect(setupName(a7)).toBe('55일 채널 돌파(장중 진입선 돌파)');
    expect(itemKey(a7)).toBe('A7_DONCHIAN_55_T2');
  });

  it('러너 적격 표지 — 첫째(서버 우선순위)를 이름 바로 뒤에, 적격·표지 없음은 말하지 않는다', () => {
    const [a2, , a7] = ov().items!;
    expect(setupLegend(a7)).toContain('55일 채널 돌파(장중 진입선 돌파) · 보정되지 않은 가격 단절 뒤 봉이 60 미만');
    expect(setupLegend(a2)).not.toContain('러너 관문 통과');
    expect(excludedBy(['RUNNER_GATE_EXCLUDED', 'OUTSIDE_RUNNER_UNIVERSE'])).toBe('RUNNER_GATE_EXCLUDED');
    expect(excludedBy(['OUTSIDE_RUNNER_UNIVERSE', 'PRICE_BREAK_UNADJUSTED'])).toBe('OUTSIDE_RUNNER_UNIVERSE');
    // 02 C1-1: 마지막 봉을 판정하지 못한 원인 — 종류의 짧은 말 + 봉/필요, 형식이 다르면 원문.
    expect(unjudgedText('BARS_SHORT_FOR_SETUP:59/60')).toBe('마지막 봉 판정 못 함 — 이력 봉 부족 59/60봉');
    expect(unjudgedText('PRICE_BREAK_UNADJUSTED:30/60')).toBe('마지막 봉 판정 못 함 — 가격 단절 뒤 봉 부족 30/60봉');
    expect(unjudgedText('ODD')).toBe('마지막 봉 판정 못 함 — ODD');
    expect(unjudgedText(null)).toBeNull();
    expect(excludedBy(['ELIGIBLE'])).toBeNull();
    expect(excludedBy(null)).toBeNull();
    expect(eligibilityText([], '가격 기준 뷰 없음')).toBe('판정 불가 — 가격 기준 뷰 없음');
    expect(eligibilityText(null, null)).toBeNull();
  });

  it('러너 시나리오와 다르면 그렇다고 말한다', () => {
    const a2 = ov().items![0];
    expect(runnerNote({ ...a2, runner: { ...a2.runner!, chart_matches_runner: false } })).toContain('차트 값이 러너 시나리오와 다름');
    expect(runnerNote({ ...a2, runner: null })).toBeNull();
  });

  it('러너 관문 — 제외는 러너 사유 코드(용어집)와 원문, 통과·판정 없음은 그 말, 결과가 없으면 까닭만', () => {
    const [a2, c4, a7] = ov().items!;
    expect(excludedLabel(c4.eligibility, c4.runner_gate, 'setupEligibilityShort')).toBe('러너 관문 제외 · 거래소 지정 종목');
    expect(excludedLabel(a2.eligibility, a2.runner_gate, 'setupEligibilityShort')).toBeNull();
    // 관문 결과 없이 표지만 온 서버(어긋남) — 표지 말 그대로
    expect(excludedLabel(['RUNNER_GATE_EXCLUDED'], null, 'setupEligibilityShort')).toBe('러너 관문 제외');
    const tip = eligibilityText(c4.eligibility, c4.eligibility_blank_reason, c4.runner_gate, null)!;
    expect(tip).toContain('러너 원문: INVEST_WARNING observed at 1791758595721750100');
    expect(tip).toContain('세션 2026-08-28');
    expect(gateNote(a2.runner_gate, null).short).toBe('러너 관문 통과');
    expect(gateNote(a7.runner_gate, null)).toMatchObject({ short: '러너 관문 판정 없음' });
    expect(gateNote(a7.runner_gate, null).tip).toContain('이 종목 신호가 관문에 오지 않음');
    expect(gateNote(a7.runner_gate, null).tip).toContain('러너 최신 세션 2026-09-02');
    expect(gateNote(null, '러너 관측 기록 파일 없음')).toEqual({ short: null, tip: '러너 관문 — 러너 관측 기록 파일 없음' });
    expect(gateNote(null, null)).toEqual({ short: null, tip: null });
    // 셋업 사실 품질 미달로 발굴에서 건너뜀(c2 관측, 02 계약 4d641bb7) — code = 사실 품질, detail = 러너 원문
    const detail = 'STRUCTURE.SETUPS DEGRADED as of 2026-10-08: worst bar 2026-09-03 DEGRADED (kr-d1 r0); 280/310 window bars below HEALTHY';
    const skipped = gateNote({ ...a7.runner_gate!, not_judged: 'SETUPS_NOT_HEALTHY', code: 'DEGRADED', detail, source: 'runner_observations.v1', observed_at: '2026-10-12T07:39:08Z' }, null);
    expect(skipped.short).toBe('러너 관문 판정 없음 · 셋업 사실 품질 저하');
    expect(skipped.tip).toContain(`러너 원문: ${detail}`);
    expect(skipped.tip).toContain('러너가 이 종목을 발굴에서 건너뜀');
    for (const q of ['DEGRADED', 'STALE', 'MISSING', 'UNSUPPORTED', 'CONFLICTED']) expect(term('dataQuality', q)?.known).toBe(true);
  });

  it('러너 H vs 검색식 H — 수로 견주고(표기 차이는 같음) 다른 칸만 말한다', () => {
    const a2 = ov().items![0];
    expect(differs('263500', 263500)).toBe(false);
    expect(differs('263500', '263500.0000')).toBe(false);
    expect(differs('29750', '29759.4230')).toBe(true);
    expect(differs(null, '1')).toBe(false);
    expect(differs('n/a', '1')).toBe(false);
    expect(runnerNote(a2)).not.toContain('검색식');
    const moved = { ...a2, runner: { ...a2.runner!, hard_stop: '263000' } };
    expect(runnerNote(moved)).toContain('러너 H 263,000(검색식 263,500)');
    const blank = { ...a2, runner: { ...a2.runner!, entry: null, invalidation: null, hard_stop: null, levels_blank_reason: 'SCENARIO_NOT_BUILT' } };
    expect(runnerLevels(blank.runner, blank)).toEqual([]);
    expect(runnerNote(blank)).toContain('러너 시나리오 전 — 러너 가격 아직 없음');
    expect(runnerLevels(null, a2)).toBeNull();
  });
});

describe('용어집 — 서버 코드마다 화면 말', () => {
  it('피벗 이름표 26종(scan-setups .8 PivotLabel) 모두 옮긴다, 모르는 코드는 그대로', () => {
    expect(SETUP_PIVOT_LABELS.filter((c) => !term('setupPivot', c)?.known)).toEqual([]);
    const d = setupDraws({ ...ov(), items: [{ ...ov().items![1], pivots: [{ at: '2026-08-27', price: 269000, label: 'NEW_LABEL' }] }] }, bars);
    expect(d.pivots[0].label).toBe('NEW_LABEL');
  });

  it('T1.2 새 셋업(scan-setups .8): C7 피보나치 선은 F 이름표(비율은 붙이지 않음) · CHoCH · 악재 날 피벗 · 셋업 이름', () => {
    const raw = structuredClone(SETUP_OVERLAY_KR) as { items: Array<Record<string, unknown>> };
    const c4 = raw.items[1] as { lines: Array<Record<string, unknown>>; pivots: Array<Record<string, unknown>> };
    c4.lines.push({ role: 'FIB', from: { at: '2026-08-27', level: 271500 }, to: { at: '2026-08-31', level: 271500 }, extend: false });
    c4.pivots.push({ at: '2026-08-28', price: 270500, label: 'CHOCH' }, { at: '2026-08-31', price: 269500, label: 'EVENT_DAY' });
    const parsed = parseSetupOverlay(raw, 'ov')!;
    const d = setupDraws(parsed, bars);
    const fib = d.lines.find((l) => l.role === 'FIB')!;
    expect(fib.label).toBe('F 271,500');
    expect(d.pivots.map((p) => p.label)).toEqual(expect.arrayContaining(['성격 변화(CHoCH) — 종가로 넘은 직전 낮은 고점', '악재 공시가 알려진 날']));
    expect(setupName({ setup: 'C7_FIB_618_RETRACE', timing: 'T4_LIMIT_AT_LINE' })).toBe('피보나치 0.618 되돌림 반등(진입선 지정가 대기)');
    expect(term('setup', 'F4_ADVERSE_ABSORB_RECLAIM')?.known).toBe(true);
    expect(term('setupRole', 'FIB')?.known).toBe(true);
  });
});

describe('셋업 검색에서 고른 셋업 강조', () => {
  it('고른 셋업만 또렷하게 — 나머지는 흐리게, 지나간 셋업은 고르지 않아도 흐리게', () => {
    const [a2, c4, a7] = ov().items!;
    expect([a2, c4, a7].map((i) => dimmed(i, null))).toEqual([false, true, true]);
    expect(dimmed(a2, 'A2_BOX_BREAKOUT_T2')).toBe(false);
    expect(dimmed(a2, 'A7_DONCHIAN_55_T2')).toBe(true);
    // 긴 타이밍 표기(T2_LINE_CROSS)도 같은 키
    expect(focused(a7, 'A7_DONCHIAN_55_T2')).toBe(true);
    expect(focused(a7, null)).toBe(false);
  });

  it('고른 셋업이 이 겹침에 없으면 강조하지 않는다', () => {
    expect(focusIn(ov(), 'A2_BOX_BREAKOUT_T2')).toBe(true);
    expect(focusIn(ov(), 'C2_EMA21_PULLBACK_T4')).toBe(false);
    expect(focusIn(ov(), null)).toBe(false);
    expect(focusIn(null, 'A2_BOX_BREAKOUT_T2')).toBe(false);
  });

  it('범례 — 고른 셋업 줄만 굵게', () => {
    const overlays = { setups: ov() } as unknown as ChartOverlays;
    const strong = (focus: string | null) => legendRows(overlays, { setups: true }, null, '일', focus).find((r) => r.key === 'setups')!.values.map((v) => v.strong ?? false);
    expect(strong('A2_BOX_BREAKOUT_T2')).toEqual([true, false, false]);
    expect(strong(null)).toEqual([false, false, false]);
  });
});

describe('지표 창 · 범례 줄', () => {
  it('셋업은 구조 묶음 첫 줄, 차트 패턴은 "매매 규칙 아님"', () => {
    const structure = INDICATORS.filter((d) => d.group === '구조').map((d) => d.key);
    expect(structure[0]).toBe('setups');
    expect(INDICATORS.find((d) => d.key === 'patterns')?.desc).toContain('매매 규칙 아님');
  });

  it('셋업이 켜져 있으면 범례에 셋업마다 한 줄', () => {
    const overlays = { setups: ov() } as unknown as ChartOverlays;
    const rows = legendRows(overlays, { setups: true }, null);
    const row = rows.find((r) => r.key === 'setups');
    expect(row?.values).toHaveLength(3);
    expect(row?.values[0].text).toContain('박스 돌파');
  });
});
