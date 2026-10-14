/**
 * 펀드 종목의 절(plan/UI.md §26.3) — 머리의 `instrument_class`(심볼 마스터가 적은 종류)가 ETF · ETP 일 때만 펀드 화면이고, 접는 절은
 * 회사에만 있는 다섯 절뿐이다. 종류 미상 · ETN · 주식은 보통 종목 화면(아무것도 접지 않는다).
 */
import { describe, expect, it } from 'vitest';
import { fixtureInstrument } from '../../../fixtures/instrument';
import { parseOverview } from '../../../data/instrument';
import { SECTION_DEFS, fundClassOf, sectionsFor } from './sections';

describe('펀드 종목의 절', () => {
  it('ETF · ETP 만 펀드 — ETN · 주식 · 리츠 · 미상은 아니다', () => {
    expect(fundClassOf('ETF')).toBe('ETF');
    expect(fundClassOf('ETP')).toBe('ETP');
    for (const other of ['ETN', 'STOCK', 'REIT', 'INVESTMENT_COMPANY', null]) expect(fundClassOf(other)).toBeNull();
  });

  it('접는 절 = 실적 · 재무제표 · 사업 · 밸류에이션 · 희석·오버행', () => {
    expect(SECTION_DEFS.filter((d) => d.company).map((d) => d.id)).toEqual(['earnings', 'statements', 'business', 'valuation', 'dilution']);
  });

  it('ETF 구성 절은 펀드에만, 투자 요약 바로 다음', () => {
    expect(sectionsFor(true).map((d) => d.id).slice(0, 3)).toEqual(['cover', 'fund', 'bot']);
    expect(sectionsFor(false).some((d) => d.id === 'fund')).toBe(false);
  });

  it('머리 응답의 종류와 그 사유를 그대로 읽는다(사유 객체는 문장으로)', () => {
    const wire = structuredClone(fixtureInstrument({ kind: 'overview', market: 'US', symbol: 'NVDA', section: 'overview' })) as { data: Record<string, unknown> };
    wire.data.instrument_class = 'ETF';
    wire.data.instrument_class_blank_reason = null;
    expect(parseOverview(wire).data.instrument_class).toBe('ETF');

    wire.data.instrument_class = null;
    wire.data.instrument_class_blank_reason = { code: 'UNJUDGEABLE', text: '심볼 마스터가 이 종목의 종류를 적지 않음 — 주식으로 추정하지 않음', input: 'symbol_master INSTRUMENT_CLASS', quality: 'UNSTATED' };
    const unstated = parseOverview(wire).data;
    expect(unstated.instrument_class).toBeNull();
    expect(unstated.instrument_class_blank_reason).toContain('주식으로 추정하지 않음');

    // 머리 밖 절(재무 등)의 응답에는 칸이 없다 — null.
    delete wire.data.instrument_class;
    delete wire.data.instrument_class_blank_reason;
    expect(parseOverview(wire).data.instrument_class).toBeNull();
  });
});
