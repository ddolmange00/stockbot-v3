import { describe, expect, it } from 'vitest';
import type { SectorGraphData } from '../../../data/atlas';
import {
  axisWindows,
  bridgeRows,
  centerCandidates,
  coords,
  decomposition,
  drawable,
  findRows,
  levelView,
  missingKinds,
  pathOfName,
  pathOfRow,
  quadrantOf,
  relationsOf,
  ROOT,
  rowVs,
  sortItems,
  summarize,
  validPath,
} from './model';

const g = (window: number, return_pct: number | null, vs_market_pct: number | null, vs_sector_pct: number | null = null, rank: number | null = null, of: number | null = null) => ({
  window,
  return_pct,
  vs_sector_pct,
  vs_market_pct,
  rank,
  of,
  members_used: 3,
  ranked_members: of,
  blank_reason: return_pct === null ? '구성 종목 2개 < 3' : null,
});

const row = (code: string, field: number, mcap: number | null, ret: [number | null, number | null], vsField: [number | null, number | null], spans: string[] | null = null, wField: number | null = null) => ({
  code,
  name: `종목${code}`,
  field,
  mcap,
  x: 0,
  y: 0,
  r: 1,
  w_field_bp: wField,
  w_sector_bp: null,
  share_of_parent_bp: wField,
  ret,
  vs_field: vsField,
  vs_sector: [null, null] as [number | null, number | null],
  pct: [null, null] as [number | null, number | null],
  marks: null,
  w52: null,
  spans,
  logo: false,
  why: ret[0] === null ? ([0, null] as [number | null, number | null]) : null,
});

/** 섹터 2(IT·FIN) · 분야 3(IT 에 둘, FIN 에 하나) · 종목 5. 값은 손으로 넣은 서버 값. */
const doc = {
  market: 'KR',
  status: 'READY',
  blank_reason: null,
  as_of: '2026-10-07',
  benchmark: { instrument_id: 'KOSPI', name: 'KOSPI', blank_reason: null },
  windows: [
    { window: 20, base_date: '2026-09-08', market_return_pct: 1.74, blank_reason: null },
    { window: 60, base_date: '2026-07-10', market_return_pct: -6.11, blank_reason: null },
  ],
  mcap_unit: 'KRW_100M',
  scale: 1,
  rules: {},
  rs_desk: null,
  rs_runner: null,
  analysis: { source: 'x', date: null, status: 'OK', instruments: 0, blank_reason: null },
  logos: { status: 'OK', count: 0, blank_reason: null, fallback: 'x' },
  taxonomy_review: null,
  counts: { instruments: 6, in_fields: 5, unassigned: 1, fields: 3, clusters: 2 },
  share_coverage: null,
  sectors: [
    { id: 'IT', name: '정보기술', cluster: 0, fields: 2, count: 4, mcap_sum: 1000, share_of_parent_bp: null, share_blank_reason: null, share_coverage: null, rs: [g(20, 6, 4.26, null, 1, 2), g(60, -3.46, 2.65, null, 1, 2)] },
    { id: 'FIN', name: '금융', cluster: 1, fields: 1, count: 1, mcap_sum: 300, share_of_parent_bp: null, share_blank_reason: null, share_coverage: null, rs: [g(20, -1, -2.74, null, 2, 2), g(60, -8, -1.89, null, 2, 2)] },
  ],
  clusters: [],
  fields: [
    { id: 'KR:ELEC', name: '전기·전자', sector: 'IT', sector_blank_reason: null, cluster: 0, x: 0, y: 0, r: 1, count: 3, share_of_parent_bp: null, share_blank_reason: null, share_coverage: null, mcap_sum: 900, leaders: 3, rs: [g(20, 6.36, 4.62, 0.36, 1, 2), g(60, -3.5, 2.61, -0.04, 2, 2)] },
    { id: 'KR:SW', name: '소프트웨어', sector: 'IT', sector_blank_reason: null, cluster: 0, x: 0, y: 0, r: 1, count: 1, share_of_parent_bp: null, share_blank_reason: null, share_coverage: null, mcap_sum: 100, leaders: 1, rs: [g(20, null, null, null), g(60, 2, 8.11, 5.46, 1, 2)] },
    { id: 'KR:BANK', name: '은행', sector: 'FIN', sector_blank_reason: null, cluster: 1, x: 0, y: 0, r: 1, count: 1, share_of_parent_bp: null, share_blank_reason: null, share_coverage: null, mcap_sum: 300, leaders: 1, rs: [g(20, -1, -2.74, 0, 1, 1), g(60, -8, -1.89, 0, 1, 1)] },
  ],
  rows: [
    row('005930', 0, 600, [5.1, -3.2], [-1.3, 0.3], ['FIN'], 6667),
    row('000660', 0, 250, [9.0, 1.0], [2.6, 4.5], null, 2778),
    row('042700', 0, 50, [null, 2.0], [null, 5.5], null, 556),
    row('035420', 1, 100, [2.0, 2.0], [0, 0], ['FIN', 'IT'], 10000),
    row('105560', 2, 300, [-1, -8], [0, 0], null, 10000),
  ],
  reasons: ['기준일 봉 없음'],
  field_edges: [],
  edges: [
    { kind: 'SAME_ISSUER', a: { market: 'KR', code: '005930', name: '종목005930' }, b: { market: 'KR', code: '005935', name: '우선주' }, basis: '같은 발행사', evidence_url: null, review_state: null, disclosed_by: null, provenance: null, quality: null, source_id: null, period: null, filing_id: null, available_at: null },
    // 공급: 000660 이 005930 에 판다 — 사는 쪽(b)이 밝힘 + 같은 쌍을 파는 쪽(a)이 CUSTOMER 로도 밝힘 → 한 상대로 합쳐 '양쪽'.
    { kind: 'SUPPLY_CHAIN', a: { market: 'KR', code: '000660', name: '종목000660' }, b: { market: 'KR', code: '005930', name: '종목005930' }, basis: 'x', evidence_url: null, review_state: null, disclosed_by: 'b', provenance: 'THIRD_PARTY_EXTRACTION', quality: 'DEGRADED', source_id: 'sampoq_sc', period: '2026-02-04', filing_id: null, available_at: null },
    { kind: 'CUSTOMER', a: { market: 'KR', code: '000660', name: '종목000660' }, b: { market: 'KR', code: '005930', name: '종목005930' }, basis: 'x', evidence_url: null, review_state: null, disclosed_by: 'a', provenance: 'THIRD_PARTY_EXTRACTION', quality: 'DEGRADED', source_id: 'sampoq_sc', period: '2026-03-01', filing_id: null, available_at: null },
    // 고객: 005930 이 105560 에 판다(파는 쪽이 밝힘).
    { kind: 'CUSTOMER', a: { market: 'KR', code: '005930', name: '종목005930' }, b: { market: 'KR', code: '105560', name: '종목105560' }, basis: 'x', evidence_url: null, review_state: null, disclosed_by: 'a', provenance: 'THIRD_PARTY_EXTRACTION', quality: 'DEGRADED', source_id: 'sampoq_sc', period: '2026-02-04', filing_id: null, available_at: null },
  ],
  edge_kinds: [
    { kind: 'SUPPLY_CHAIN', level: 'INSTRUMENT', label: '공급망', source: 'DART', basis: 'x', markets: [{ market: 'KR', status: 'NO_PRODUCER', blank_reason: '공시 원문에서 공급 관계를 뽑는 생산자가 없음' }] },
    { kind: 'SAME_ISSUER', level: 'INSTRUMENT', label: '같은 발행사', source: 'x', basis: 'x', markets: [{ market: 'KR', status: 'OK', blank_reason: null }] },
  ],
  gaps: [],
} as unknown as SectorGraphData;

const axes = axisWindows(doc);

describe('흐름 지도 단계', () => {
  it('시장 단계 = 섹터, 좌표 = 긴 창·짧은 창 부모 대비(서버 값 그대로)', () => {
    const v = levelView(doc, ROOT);
    expect(axes).toEqual({ long: 60, short: 20 });
    expect(v.level).toBe('MARKET');
    expect(v.items.map((i) => i.id)).toEqual(['IT', 'FIN']);
    expect(coords(v.items[0], axes)).toEqual({ x: 2.65, y: 4.26 });
    expect(v.items[0].mcap).toBe(1000);
    expect(v.items[0].shareBp).toBeNull(); // 섹터 비중은 생산자 뒤(§21.3 I)
    expect(v.parentWindows).toEqual([
      { window: 20, ret: 1.74, blank: null },
      { window: 60, ret: -6.11, blank: null },
    ]);
  });

  it('섹터 단계 = 그 섹터 분야(vs 섹터), 값 없는 창은 null + 서버 사유', () => {
    const v = levelView(doc, { sector: 'IT', field: null });
    expect(v.items.map((i) => i.id)).toEqual(['KR:ELEC', 'KR:SW']);
    expect(coords(v.items[0], axes)).toEqual({ x: -0.04, y: 0.36 });
    const sw = v.items[1];
    expect(coords(sw, axes)).toEqual({ x: 5.46, y: null });
    expect(sw.windows.find((w) => w.window === 20)?.blank).toBe('구성 종목 2개 < 3');
  });

  it('분야 단계 = 구성 종목(vs 분야 · 분야 안 비중 bp · 걸친 섹터)', () => {
    const v = levelView(doc, { sector: 'IT', field: 0 });
    expect(v.level).toBe('FIELD');
    expect(v.items.map((i) => i.code)).toEqual(['005930', '000660', '042700']);
    expect(coords(v.items[1], axes)).toEqual({ x: 4.5, y: 2.6 });
    expect(v.items[0].shareBp).toBe(6667);
    expect(v.items[0].spans).toEqual(['FIN']);
    expect(v.items[2].windows.find((w) => w.window === 20)?.blank).toBe('기준일 봉 없음');
  });

  it('서버가 5세션 창을 실으면(§21.3 E) 창 목록에 5 가 들고 x·y 는 그대로 60·20, 종목 값은 행 w5', () => {
    const doc5 = {
      ...doc,
      windows: [{ window: 5, base_date: '2026-09-30', market_return_pct: 0.5, blank_reason: null }, ...doc.windows],
      rows: doc.rows.map((r, i) => ({ ...r, w5: i === 0 ? { ret: 1.2, vs_field: -0.4, vs_sector: 0.1, pct: 40, mark: 0, why: null } : i === 1 ? { ret: null, vs_field: null, vs_sector: null, pct: null, mark: 0, why: 0 } : null })),
    } as SectorGraphData;
    expect(axisWindows(doc5)).toEqual({ long: 60, short: 20 });
    const v = levelView(doc5, { sector: 'IT', field: 0 });
    const at5 = (k: number) => v.items[k].windows.find((w) => w.window === 5);
    expect(at5(0)).toEqual({ window: 5, ret: 1.2, vs: -0.4, blank: null, rank: null });
    expect(at5(1)?.blank).toBe('기준일 봉 없음');
    expect(at5(2)).toEqual({ window: 5, ret: null, vs: null, blank: '이 창 값 없음', rank: null });
    expect(rowVs(doc5.rows[0], 5, 'vs_sector')).toBe(0.1);
    expect(rowVs(doc5.rows[0], 60, 'vs_field')).toBe(0.3);
  });

  it('섹터·분야 비중은 서버 share_of_parent_bp 와 사유 그대로(§21.3 I), 이전 서버면 null', () => {
    const withShares = {
      ...doc,
      share_coverage: { known: 2, count: 2 },
      sectors: doc.sectors.map((s, i) => ({ ...s, share_of_parent_bp: i === 0 ? 7692 : 2308, share_blank_reason: null, share_coverage: { known: s.fields, count: s.fields } })),
      fields: doc.fields.map((f, i) => ({ ...f, share_of_parent_bp: i === 0 ? 9000 : i === 1 ? 1000 : 10000, share_blank_reason: null, share_coverage: { known: f.count, count: f.count } })),
    } as SectorGraphData;
    expect(levelView(withShares, ROOT).items.map((i) => i.shareBp)).toEqual([7692, 2308]);
    expect(levelView(withShares, { sector: 'IT', field: null }).items.map((i) => i.shareBp)).toEqual([9000, 1000]);
    const blank = { ...withShares, fields: withShares.fields.map((f, i) => (i === 1 ? { ...f, share_of_parent_bp: null, share_blank_reason: '구성 종목 시총을 몰라 비중 없음(분모에서 뺌)' } : f)) } as SectorGraphData;
    expect(levelView(blank, { sector: 'IT', field: null }).items[1]).toMatchObject({ shareBp: null, shareBlank: '구성 종목 시총을 몰라 비중 없음(분모에서 뺌)' });
    // 이전 서버(필드 없음) — 화면이 지어내지 않는다.
    expect(levelView(doc, ROOT).items.every((i) => i.shareBp === null && i.shareBlank === null)).toBe(true);
  });

  it('사분면은 부호 정의만(값 없으면 null)', () => {
    expect(quadrantOf(1, 1)).toBe('LEAD');
    expect(quadrantOf(1, -1)).toBe('WEAK');
    expect(quadrantOf(-1, -1)).toBe('LAG');
    expect(quadrantOf(-1, 1)).toBe('IMPR');
    expect(quadrantOf(0, 0)).toBe('LEAD');
    expect(quadrantOf(null, 1)).toBeNull();
  });

  it('요약 = 사분면 개수와 긴 창 최강·최약(값 없는 항목은 따로 센다)', () => {
    const s = summarize(levelView(doc, { sector: 'IT', field: 0 }), axes);
    expect(s.counts).toEqual({ LEAD: 1, WEAK: 1, LAG: 0, IMPR: 0 }); // 000660 (4.5, 2.6) · 005930 (0.3, −1.3)
    expect(s.unknown).toBe(1); // 042700 은 20세션 값 없음
    expect(s.best?.code).toBe('042700');
    expect(s.worst?.code).toBe('005930');
  });

  it('정렬은 값의 순서(값 없음은 뒤)', () => {
    const v = levelView(doc, { sector: 'IT', field: 0 });
    expect(sortItems(v.items, 'short', axes).map((i) => i.code)).toEqual(['000660', '005930', '042700']);
    expect(sortItems(v.items, 'mcap', axes).map((i) => i.code)).toEqual(['005930', '000660', '042700']);
  });

  it('많은 종목은 시총 큰 순으로만 그림에 올린다', () => {
    const v = levelView(doc, { sector: 'IT', field: 0 });
    const d = drawable(v, 2);
    expect(d.shown.map((i) => i.code)).toEqual(['005930', '000660']);
    expect(d.hidden).toBe(1);
    expect(drawable(levelView(doc, ROOT), 1).hidden).toBe(0); // 섹터·분야 단계는 자르지 않는다
  });
});

describe('수익 분해 = 서버 조각 나열', () => {
  it('종목: 시장 + 섹터 초과 + 분야 초과 + 종목 고유, 합계 = 종목 수익률(서버)', () => {
    const d = decomposition(doc, { sector: 'IT', field: 0, row: 1 }, 20);
    expect(d.rows.map((r) => [r.label.split('(')[0], r.value])).toEqual([
      ['국장 시장', 1.74],
      ['섹터 초과', 4.26],
      ['분야 초과', 0.36],
      ['종목 고유', 2.6],
    ]);
    expect(d.total).toEqual({ label: '종목000660', value: 9.0, blank: null });
  });

  it('섹터만 고르면 두 조각, 합계 = 섹터 수익률', () => {
    const d = decomposition(doc, { sector: 'FIN', field: null, row: null }, 60);
    expect(d.rows.map((r) => r.value)).toEqual([-6.11, -1.89]);
    expect(d.total.value).toBe(-8);
  });

  it('값이 없으면 null + 사유(0 으로 채우지 않음)', () => {
    const d = decomposition(doc, { sector: 'IT', field: 0, row: 2 }, 20);
    expect(d.rows[3]).toMatchObject({ value: null, blank: '기준일 봉 없음' });
    expect(d.total.value).toBeNull();
  });
});

describe('걸친 종목 · 관계', () => {
  it('걸친 종목 = spans 가 있는 행, 범위에 따라 거른다', () => {
    expect(bridgeRows(doc, ROOT).map((b) => b.code)).toEqual(['035420', '005930']);
    expect(bridgeRows(doc, { sector: 'FIN', field: null }).map((b) => b.code)).toEqual(['035420', '005930']);
    expect(bridgeRows(doc, { sector: 'IT', field: 1 }).map((b) => b.code)).toEqual(['035420']);
    expect(bridgeRows(doc, ROOT)[1]).toMatchObject({ home: 'IT', spans: ['FIN'] });
  });

  it('관계 = 같은 분야 동종(시총 순) + 서버 선, 공급·고객은 서버 사유 그대로', () => {
    const r = relationsOf(doc, 0);
    expect(r.peers.map((i) => doc.rows[i].code)).toEqual(['000660', '042700']);
    expect(r.edges).toHaveLength(1);
    expect(r.edges[0]).toMatchObject({ kind: 'SAME_ISSUER', row: null });
    // 공급·고객은 따로 — a = 파는 쪽 기준으로 가운데(005930)에서 본 공급사·고객, 같은 상대 두 선은 하나로(양쪽 공시).
    expect(r.supply.map((x) => [x.other.code, x.side, x.disclosedBy, x.provenance])).toEqual([
      ['105560', 'customer', 'center', 'THIRD_PARTY_EXTRACTION'], // 시총 300
      ['000660', 'supplier', 'both', 'THIRD_PARTY_EXTRACTION'], // 시총 250
    ]);
    // 반대편에서 보면 방향이 뒤집힌다.
    expect(relationsOf(doc, 1).supply.map((x) => [x.other.code, x.side])).toEqual([['005930', 'customer']]);
    expect(missingKinds(doc, ['SUPPLY_CHAIN', 'CUSTOMER', 'SAME_ISSUER'])).toEqual([
      { kind: 'SUPPLY_CHAIN', label: '공급망', reason: '공시 원문에서 공급 관계를 뽑는 생산자가 없음' },
    ]);
  });

  it('가운데 후보 = 범위 안 시총 큰 순', () => {
    expect(centerCandidates(doc, ROOT, 3).map((i) => doc.rows[i].code)).toEqual(['005930', '105560', '000660']);
    expect(centerCandidates(doc, { sector: 'IT', field: null }).map((i) => doc.rows[i].code)).toEqual(['005930', '000660', '035420', '042700']);
  });
});

describe('찾기·경로', () => {
  it('검색과 종목의 단계', () => {
    expect(findRows(doc, '0006')).toEqual([1]);
    expect(pathOfRow(doc, 3)).toEqual({ sector: 'IT', field: 1 });
  });

  it('브리핑 이름은 글자가 같을 때만 잇는다', () => {
    expect(pathOfName(doc, '전기·전자')).toEqual({ sector: 'IT', field: 0 });
    expect(pathOfName(doc, '금융')).toEqual({ sector: 'FIN', field: null });
    expect(pathOfName(doc, '전기전자')).toBeNull();
  });

  it('없는 경로는 시장 단계로', () => {
    expect(validPath(doc, { sector: 'IT', field: 9 })).toEqual(ROOT);
    expect(validPath(doc, { sector: 'NOPE', field: null })).toEqual(ROOT);
    expect(validPath(doc, { sector: null, field: 2 })).toEqual({ sector: 'FIN', field: 2 });
  });
});
