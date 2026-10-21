/**
 * FIX-1021 B6 (a) 종목 등락 — `ui.market_map.v1` 행 13열(close_change_bp · close_date) · counts.close_change_known ·
 * day_change{basis, unit, rule, live}, 그리고 화면 갈래 고르기(장중 스윕 LIVE = 오늘, 아니면 지난 세션 종가 — 섞지 않음).
 * 입력 = 생산자 골든의 앞 11열 + 이 시험이 붙인 두 열(골든 재생성 전에도 같은 모양을 시험한다).
 */
import { describe, expect, it } from 'vitest';
import { parseMarketMap } from '../../data/atlas';
import type { AtlasIntradayData } from '../../data/atlasIntraday';
import { ContractError } from '../../data/guard';
import { atlasEnvelope } from '../../fixtures/index';
import { bpPct, dayChanges, sectorMovers } from './dayChange';

type Loose = Record<string, any>;
const COLS = ['code', 'name', 'board', 'sector', 'industry', 'fund', 'mcap', 'x', 'y', 'r', 'bot', 'close_change_bp', 'close_date'];

/** 골든 행마다 등락(bp)을 붙인 사본 — 첫 행은 값 없음(null 두 칸). */
function withChange(): Loose {
  const env = structuredClone(atlasEnvelope('atlasMapKr')) as Loose;
  const d = env.data;
  d.columns = COLS;
  d.rows = (d.rows as unknown[][]).map((r, i) => [...r.slice(0, 11), i === 0 ? null : (i % 2 ? 1 : -1) * (100 + i * 37), i === 0 ? null : '2026-10-20']);
  d.counts = { ...d.counts, close_change_known: d.rows.length - 1 };
  d.day_change = { basis: 'D1_LAST_TWO_COMPLETED_CLOSES', unit: 'bp', rule: '레이크 일봉 마지막 두 완료 종가', live: 'ui.atlas_intraday.v1' };
  return env;
}

describe('ui.market_map.v1 종목 등락(13열)', () => {
  it('부호 있는 bp · 날짜 · 기준을 그대로 읽는다', () => {
    const d = parseMarketMap(withChange()).data;
    expect(d.nodes[0].close_change_bp).toBeNull();
    expect(d.nodes[0].close_date).toBeNull();
    expect(d.nodes.slice(1).some((n) => (n.close_change_bp ?? 0) < 0)).toBe(true);
    expect(d.nodes[1].close_date).toBe('2026-10-20');
    expect(d.counts.close_change_known).toBe(d.nodes.length - 1);
    expect(d.day_change.basis).toBe('D1_LAST_TWO_COMPLETED_CLOSES');
  });

  it('옛 11열 · 소수 bp · 틀린 날짜는 계약 불일치', () => {
    const old = withChange();
    old.data.columns = COLS.slice(0, 11);
    old.data.rows = (old.data.rows as unknown[][]).map((r) => r.slice(0, 11));
    expect(() => parseMarketMap(old)).toThrow(ContractError);
    const frac = withChange();
    frac.data.rows[1][11] = 1.5;
    expect(() => parseMarketMap(frac)).toThrow(ContractError);
    const day = withChange();
    day.data.rows[1][12] = '20261020';
    expect(() => parseMarketMap(day)).toThrow(ContractError);
  });

  it('장중 스윕이 LIVE 가 아니면 종가 등락 한 갈래 · 섹터 상·하위는 값 순서(부호별)', () => {
    const d = parseMarketMap(withChange()).data;
    const ch = dayChanges(d, null);
    expect(ch.basis).toBe('CLOSE');
    expect(ch.bp.size).toBe(d.nodes.length - 1);
    const sector = d.nodes[1].sector;
    const m = sectorMovers(d, sector, ch, 5);
    expect(m.members).toBe(d.nodes.filter((n) => n.sector === sector).length);
    expect(m.up.every((r) => r.bp > 0)).toBe(true);
    expect(m.down.every((r) => r.bp < 0)).toBe(true);
    expect(m.up.map((r) => r.bp)).toEqual([...m.up.map((r) => r.bp)].sort((a, b) => b - a));
    expect(m.down.map((r) => r.bp)).toEqual([...m.down.map((r) => r.bp)].sort((a, b) => a - b));
    expect(m.dates).toEqual(m.known ? ['2026-10-20'] : []);
  });

  it('장중 스윕 LIVE 면 스윕 값만(종가 값과 섞지 않음)', () => {
    const d = parseMarketMap(withChange()).data;
    const intraday = { status: 'LIVE', as_of: '2026-10-21T01:00:00Z', stocks: [{ code: d.nodes[0].code, change_bp: -250, price: 1, received_at_ms: 0, turnover: null }] } as unknown as AtlasIntradayData;
    const ch = dayChanges(d, intraday);
    expect(ch.basis).toBe('LIVE');
    expect([...ch.bp.entries()]).toEqual([[d.nodes[0].code, -250]]);
    expect(dayChanges(d, { ...intraday, status: 'CLOSED' } as AtlasIntradayData).basis).toBe('CLOSE');
  });

  it('bp 표기', () => {
    expect(bpPct(123)).toBe('+1.23%');
    expect(bpPct(-40)).toBe('−0.40%');
    expect(bpPct(0)).toBe('0.00%');
  });
});
