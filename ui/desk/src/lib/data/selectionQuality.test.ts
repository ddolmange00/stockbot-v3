/**
 * §3-2a 선정 품질 축 가드 — 서버 블록(surface_http/analysis/selection.rs, tests/surface_selection.rs 의 모양)을 그대로 읽고,
 * MISSING 은 null(사유 = 서버 코드)로 두며 0·false 로 바꾸지 않는다. 계약이 어긋나면 멈춘다.
 */
import { describe, expect, it } from 'vitest';
import { say, term } from '../glossary';
import { ContractError } from './guard';
import { parseSelectionQuality } from './selectionQuality';

const FACTS = {
  authority: 'OBSERVATION_WEIGHT_0',
  set: 'scrin_select',
  feature_version: '1.0.0',
  session: '2026-10-06',
  cutoff_at: '2026-10-06T21:00:00.000000Z',
  produced_at: '2026-10-06T21:40:00.000000Z',
  eligible: true,
  ineligible_bits: 0,
  ineligible: [],
  rules: [
    { id: 'rule_a_trend_cash', tag: 'SELECT_QUALITY_TREND_CASH', verdict: true, missing_reason: null, missing_reason_code: null, pctile: 0.06 },
    { id: 'rule_b_high_value', tag: 'SELECT_QUALITY_HIGH_VALUE', verdict: null, missing_reason: 'financial_input_missing', missing_reason_code: 3, pctile: null },
  ],
  factors: { near_high: 0.96, trend_tpl: 1, cash_quality: 1, earn_yield: null, adv20_research: 1.2e12 },
  fund_fiscal_year: 2025,
  fund_scope: 'consolidated',
  blank_reason: null,
};

describe('selection_quality', () => {
  it('서버 사실을 그대로 — MISSING 규칙은 null + 서버 사유', () => {
    const q = parseSelectionQuality(FACTS, 'body.selection_quality');
    if (q?.kind !== 'facts') throw new Error('facts');
    expect(q.session).toBe('2026-10-06');
    expect(q.rules[0]).toEqual({ id: 'rule_a_trend_cash', tag: 'SELECT_QUALITY_TREND_CASH', verdict: true, missingReason: null, missingReasonCode: null, pctile: 0.06 });
    expect(q.rules[1].verdict).toBeNull();
    expect(say('selectMissing', q.rules[1].missingReason)).toBe('규칙의 재무 입력 없음');
    expect(q.rules[1].missingReasonCode).toBe(3);
    expect(q.factors.earn_yield).toBeNull();
    expect(q.fundScope).toBe('consolidated');
  });

  it('모집단 밖 = 서버가 나눈 탈락 조건 코드', () => {
    const q = parseSelectionQuality(
      { ...FACTS, eligible: false, ineligible_bits: 10, ineligible: ['price_below_floor', 'history_short'], fund_fiscal_year: null, fund_scope: null },
      'p',
    );
    if (q?.kind !== 'facts') throw new Error('facts');
    expect(q.ineligible?.map((c) => say('selectIneligible', c))).toEqual(['종가 1,000원 미만', '한 구간 252세션 미달·단절']);
    expect(q.fundFiscalYear).toBeNull();
  });

  it('이전 판본(사유 행 없음)은 추측하지 않고 미기록으로 · 사유 코드 칸이 없는 서버도 읽는다', () => {
    const rules = [
      { id: 'rule_a_trend_cash', tag: 'SELECT_QUALITY_TREND_CASH', verdict: null, missing_reason: 'unrecorded', missing_reason_code: null, pctile: null },
      { id: 'rule_b_high_value', tag: 'SELECT_QUALITY_HIGH_VALUE', verdict: null, missing_reason: 'unlisted_reason_code', pctile: null },
    ];
    const q = parseSelectionQuality({ ...FACTS, rules }, 'p');
    if (q?.kind !== 'facts') throw new Error('facts');
    expect(say('selectMissing', q.rules[0].missingReason)).toBe('사유 미기록 (이전 판본)');
    expect(q.rules[1].missingReasonCode).toBeNull();
    expect(say('selectMissing', 'not_produced')).toBe('규칙 행 없음');
    // 생산자 표 stock_analysis::screen_inputs::SELECT_MISSING_REASONS(1~4)의 이름은 전부 사전에 있다.
    for (const code of ['outside_population', 'no_annual_statement', 'financial_input_missing', 'no_score']) {
      expect(term('selectMissing', code)?.known, code).toBe(true);
    }
  });

  it('공백 블록 = 사유만, 블록 없는 서버 판본 = null', () => {
    expect(parseSelectionQuality({ blank_reason: 'US 선정 품질 축 미생산 — 국장만' }, 'p')).toEqual({ kind: 'blank', blankReason: 'US 선정 품질 축 미생산 — 국장만' });
    expect(parseSelectionQuality(null, 'p')).toBeNull();
    expect(parseSelectionQuality(undefined, 'p')).toBeNull();
  });

  it('계약이 어긋나면 멈춘다 — 가중 0 표지 없음 · 모르는 규칙 · 0/1 대신 숫자 판정', () => {
    expect(() => parseSelectionQuality({ ...FACTS, authority: 'SELECTION' }, 'p')).toThrow(ContractError);
    expect(() => parseSelectionQuality({ ...FACTS, rules: [{ ...FACTS.rules[0], id: 'rule_c' }] }, 'p')).toThrow(ContractError);
    expect(() => parseSelectionQuality({ ...FACTS, rules: [{ ...FACTS.rules[0], verdict: 1 }] }, 'p')).toThrow(ContractError);
  });

  it('태그 edge 표의 태그 이름', () => {
    expect(say('tag', 'SELECT_QUALITY_TREND_CASH')).toBe('선정 품질 ⓐ 추세·현금 상위 10%');
    expect(say('tag', 'SELECT_QUALITY_HIGH_VALUE')).toBe('선정 품질 ⓑ 고가 근접·이익수익률 상위 10%');
    expect(say('tag', 'SELECT_QUALITY_JUDGED')).toBe('선정 품질 판정됨');
  });
});
