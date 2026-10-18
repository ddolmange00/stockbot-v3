import { describe, expect, it } from 'vitest';
import { parseAtlasIntraday } from './atlasIntraday';
import { ContractError } from './guard';

/** Rust `surface_http/atlas/intraday.rs` `model` 의 모양 그대로(국장, 장중). */
function kr(): Record<string, unknown> {
  return {
    schema: 'ui.atlas_intraday.v1',
    snapshot_id: '0123456789abcdef',
    generated_at: '2026-10-13T01:05:00.000000Z',
    source: { kind: 'LEGACY_IMPORT', files: [{ name: 'live_sweep', path: 'C:\\stock\\state\\live_sweep.v1.sqlite', mtime: null, status: 'OK', blank_reason: null }] },
    data: {
      market: 'KR',
      status: 'LIVE',
      blank_reason: null,
      session_state: 'REGULAR',
      as_of: '2026-10-13T01:04:41.000000Z',
      index_as_of: '2026-10-13T01:04:20.000000Z',
      source: {
        stock: {
          tr: 'FHKST11300006',
          cadence_s: 60,
          basis: '국장 지도 전 종목 2719 · KIS 업종지수 46',
          last_cycle: { id: 7, started_at: '2026-10-13T01:04:10.000000Z', finished_at: '2026-10-13T01:04:41.000000Z', asked: 2719, answered: 2716, failed: 0, rate_limited: 1, quiet: false, basis: '국장 지도 전 종목 2719 · KIS 업종지수 46', note: null },
        },
        index: { tr: 'FHPUP02100000', cadence_s: 60, last_cycle: null },
        store_generation: 7,
      },
      rule: { version: 'atlas-intraday.2026-10-12.1', field: 'f', sector: 's', caps: 'c' },
      taxonomy_review: 'PROPOSED',
      sectors: [
        {
          id: 'TECH',
          name: '정보기술',
          change_pct: -1.25,
          coverage_bp: 10000,
          source: { kind: 'FIELDS' },
          fields: 3,
          fields_priced: 3,
          adv: 120,
          dec: 300,
          limit_up: 1,
          limit_down: null,
          tail: { columns: ['minute_ms', 'change_pct'], points: [[1791853260000, -0.4], [1791853320000, -1.25]] },
          blank_reason: null,
        },
      ],
      fields: [
        {
          id: 'KR:ELEC',
          name: '전기·전자',
          sector: { id: 'TECH', name: '정보기술' },
          source: 'SECTOR_INDEX',
          change_pct: -1.5,
          coverage_bp: 10000,
          members: 300,
          priced: 298,
          adv: 80,
          dec: 200,
          limit_up: 1,
          limit_down: null,
          codes: [{ code: '0013', board: 'KOSPI', value: 2587.35, change_pct: -1.6, adv: 30, dec: 90, missing: [] }],
          movers: { up: [{ code: '000660', name: 'SK하이닉스', change_pct: 2.1 }], down: [] },
          blank_reason: null,
        },
      ],
      stock_columns: ['code', 'change_bp', 'price', 'received_at_ms', 'turnover'],
      price_scale: 0,
      turnover_unit: 'KRW',
      turnover_blank_reason: null,
      stocks: [
        ['000660', 210, 182000, 1791853481000, 412000000000],
        ['005930', -125, 61200, 1791853481000, null],
      ],
      gaps: [],
    },
  };
}

describe('ui.atlas_intraday.v1 가드', () => {
  it('생산자 모양을 그대로 통과시킨다 — 음수 등락(bp)·꼬리·움직인 종목', () => {
    const env = parseAtlasIntraday(kr());
    expect(env.data.status).toBe('LIVE');
    expect(env.data.sectors[0].tail?.points).toHaveLength(2);
    expect(env.data.sectors[0].source).toEqual({ kind: 'FIELDS', fund: null });
    expect(env.data.stocks[1]).toEqual({ code: '005930', change_bp: -125, price: 61200, received_at_ms: 1791853481000, turnover: null });
    expect(env.data.stocks[0].turnover).toBe(412000000000);
    expect(env.data.fields[0].movers.up[0].name).toBe('SK하이닉스');
    expect(env.data.source.stock.last_cycle?.rate_limited).toBe(1);
  });

  it('스윕이 없으면 NOT_READY + 사유, 값은 비어 있다(0 으로 채우지 않는다)', () => {
    const raw = kr();
    const d = raw.data as Record<string, unknown>;
    Object.assign(d, { status: 'NOT_READY', blank_reason: '스윕 저장소 없음', as_of: null, index_as_of: null, sectors: [], fields: [], stocks: [] });
    const env = parseAtlasIntraday(raw);
    expect(env.data.sectors).toEqual([]);
    expect(env.data.blank_reason).toBe('스윕 저장소 없음');
  });

  it('종목 열 순서가 계약과 다르면 계약 불일치', () => {
    const raw = kr();
    (raw.data as Record<string, unknown>).stock_columns = ['code', 'price', 'change_bp', 'received_at_ms', 'turnover'];
    expect(() => parseAtlasIntraday(raw)).toThrow(ContractError);
  });

  it('모르는 상태 값은 계약 불일치', () => {
    const raw = kr();
    (raw.data as Record<string, unknown>).status = 'OPEN';
    expect(() => parseAtlasIntraday(raw)).toThrow(ContractError);
  });
});
