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

  it('접는 것 = 실적 · 재무제표 · 밸류에이션 · 사업 · 희석·오버행(절 전체 = 실적·밸류 · 사업, 수급·주주는 희석 부분만)', () => {
    expect(SECTION_DEFS.filter((d) => d.company).map((d) => d.id)).toEqual(['fundamentals', 'business']);
    const parts = SECTION_DEFS.flatMap((d) => d.parts.filter((p) => p.company).map((p) => p.report));
    expect(parts).toEqual(['earnings', 'statements', 'valuation', 'business', 'dilution']);
  });

  it('탭 = DESK-1101 §5-8 순서(분석 리포트 · AI 인사이트 · …, 봇 판단 탭 없음) — 펀드는 사업 자리에 ETF 구성, 근거는 목차 밖', () => {
    expect(sectionsFor(false).map((d) => d.label)).toEqual(['분석 리포트', 'AI 인사이트', '실적·밸류', '사업', '수급·주주', '섹터', '공시·뉴스·일정']);
    expect(sectionsFor(true).map((d) => d.id)).toEqual(['summary', 'insight', 'fundamentals', 'fund', 'ownership', 'sector', 'news']);
    expect(SECTION_DEFS.some((d) => (d.id as string) === 'bot')).toBe(false);
    expect(SECTION_DEFS.find((d) => d.id === 'evidence')?.hidden).toBe(true);
  });

  it('합친 절은 옛 절 needs 의 합을 받고, 옛 리포트 절 id 를 하나도 잃지 않는다', () => {
    const reports = SECTION_DEFS.flatMap((d) => d.parts.map((p) => p.report));
    expect([...reports].sort()).toEqual(['business', 'calendar', 'cover', 'dilution', 'earnings', 'market', 'risks', 'shareholder', 'statements', 'valuation']);
    const needs = (id: string) => [...(SECTION_DEFS.find((d) => d.id === id)?.needs ?? [])].sort();
    expect(needs('fundamentals')).toEqual(['consensus', 'financials', 'report']);
    expect(needs('ownership')).toEqual(['flow', 'nport', 'relations', 'report']);
    expect(needs('news')).toEqual(['consensus', 'news', 'report']);
    expect(needs('sector')).toEqual(['relations']);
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
