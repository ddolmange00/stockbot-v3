import { describe, expect, it } from 'vitest';
import type { SectorGraphData } from '../../../data/atlas';
import type { RotationData } from '../../../data/atlasRotation';
import { pctText } from '../graph';
import { sceneOf } from './scene';
import {
  attachFund,
  attachRotation,
  axisWindows,
  coordBlank,
  coordText,
  quadrantAt,
  seriesAt,
  streakAt,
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
  quadrantWords,
  type FundSeries,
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
    { kind: 'SAME_ISSUER', a: { market: 'KR', code: '005930', name: '종목005930' }, b: { market: 'KR', code: '005935', name: '우선주' }, basis: '같은 발행사', evidence_url: null, review_state: null, disclosed_by: null, provenance: null, quality: null, source_id: null, period: null, filing_id: null, available_at: null, available_date: null, weight_pct: null },
    // 공급: 000660 이 005930 에 판다 — 사는 쪽(b)이 밝힘 + 같은 쌍을 파는 쪽(a)이 CUSTOMER 로도 밝힘 → 한 상대로 합쳐 '양쪽'.
    { kind: 'SUPPLY_CHAIN', a: { market: 'KR', code: '000660', name: '종목000660' }, b: { market: 'KR', code: '005930', name: '종목005930' }, basis: 'x', evidence_url: null, review_state: null, disclosed_by: 'b', provenance: 'THIRD_PARTY_EXTRACTION', quality: 'DEGRADED', source_id: 'sampoq_sc', period: '2026-02-04', filing_id: null, available_at: null, available_date: null, weight_pct: null },
    { kind: 'CUSTOMER', a: { market: 'KR', code: '000660', name: '종목000660' }, b: { market: 'KR', code: '005930', name: '종목005930' }, basis: 'x', evidence_url: null, review_state: null, disclosed_by: 'a', provenance: 'THIRD_PARTY_EXTRACTION', quality: 'DEGRADED', source_id: 'sampoq_sc', period: '2026-03-01', filing_id: null, available_at: null, available_date: null, weight_pct: null },
    // 고객: 005930 이 105560 에 판다(파는 쪽이 밝힘).
    { kind: 'CUSTOMER', a: { market: 'KR', code: '005930', name: '종목005930' }, b: { market: 'KR', code: '105560', name: '종목105560' }, basis: 'x', evidence_url: null, review_state: null, disclosed_by: 'a', provenance: 'THIRD_PARTY_EXTRACTION', quality: 'DEGRADED', source_id: 'sampoq_sc', period: '2026-02-04', filing_id: null, available_at: null, available_date: null, weight_pct: null },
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


/** 회전 문서(§21.3) — 서버 모양 그대로의 손 문서: 시장 단계, 섹터 둘(IT 는 값, FIN 은 서버가 비움), 축 4세션. */
const rot = {
  market: 'KR',
  parent: { kind: 'MARKET', id: 'KR', name: 'KOSPI' },
  status: 'READY',
  blank_reason: null,
  as_of: '2026-10-07',
  computed_at: null,
  benchmark: null,
  weight_basis: { source: 'kis_value_master', as_of: null, rule: 'FIXED_ASOF_CAP', use: 'DISPLAY_ONLY', scan_input: false, note: null },
  params: { ema_fast: 12, ema_slow: 36, momentum_lag: 10, tail_max: 40, published: 120, warmup: 108, gap_restart_after: 5, k_basis: 'TRAILING_252', k_window: 252, k_min_sessions: 60, min_members: 3, days: 4 },
  rule: '',
  axis: ['2026-10-01', '2026-10-02', '2026-10-06', '2026-10-07'],
  k: [1, 1, 1, 1],
  parent_level: [100, 101, 102, 101],
  children: [
    { kind: 'SECTOR', id: 'IT', code: null, name: '정보기술', mcap: 1000, share_of_parent_bp: 7692, share_blank_reason: null, level: [100, 102, 103, 104], rel: [100, 101, 101, 103], ratio: [99, 99.5, null, 101], momentum: [100.5, 101, null, 99], quadrant: ['IMPR', 'IMPR', null, 'WEAK'], gaps: [{ from: '2026-10-06', to: '2026-10-06', restarted: false }], windows: [], blank_reason: null },
    { kind: 'SECTOR', id: 'FIN', code: null, name: '금융', mcap: 300, share_of_parent_bp: 2308, share_blank_reason: null, level: null, rel: [null, null, null, null], ratio: [null, null, null, null], momentum: [null, null, null, null], quadrant: [null, null, null, null], gaps: [], windows: [], blank_reason: '구성 종목 중 시총·종가가 있는 종목이 어느 세션에도 3 미만 — 묶음 지수 없음' },
  ],
  share_coverage: { known: 2, count: 2 },
  truncated: false,
} as unknown as RotationData;

describe('상대 추세 회전 보기(§21.3) — 서버 배열을 고르고 놓을 뿐', () => {
  const view = attachRotation(levelView(doc, ROOT), doc, rot);
  const at = (t: number) => ({ ...axes, rot: { t, dates: rot.axis } });
  const sIT = view.items.find((i) => i.key === 'S:IT')!;
  const fin = view.items.find((i) => i.key === 'S:FIN')!;

  it('열쇠가 같은 자식만 붙고, 좌표 = (상대 추세 − 100, 추세 변화 − 100)', () => {
    expect(sIT.rot?.ratio).toEqual([99, 99.5, null, 101]);
    expect(coords(sIT, at(3))).toEqual({ x: 1, y: -1 });
    expect(coordText(1, at(3))).toBe('101.00');
    expect(coordText(1, axes)).toBe(pctText(1, '%p'));
  });

  it('사분면은 서버 코드, 체류 = 그 코드의 연속 길이, 빈 날은 값 없음', () => {
    expect(quadrantAt(sIT, at(1))).toBe('IMPR');
    expect(streakAt(sIT, at(1))).toBe(2);
    expect(quadrantAt(sIT, at(3))).toBe('WEAK');
    expect(streakAt(sIT, at(3))).toBe(1);
    expect(coords(sIT, at(2))).toEqual({ x: null, y: null });
    expect(coordBlank(sIT, at(2), 'x')).toContain('그 세션 값 없음');
  });

  it('서버가 비운 자식은 사유 그대로, 그림에 못 올린다', () => {
    expect(coordBlank(fin, at(3), 'x')).toContain('3 미만');
    const build = sceneOf(view, at(3), 20, 'KRW_100M', new Set(), 3);
    expect(build.unplaced.map((u) => u.key)).toEqual(['S:FIN']);
    expect(build.scene.axisBase).toBe(100);
    expect(build.scene.axisNames).toEqual({ x: '상대 추세', y: '추세 변화' });
  });

  it('재생 중 두 세션 사이는 이어 그리기만(앞뒤가 다 있을 때) · 꼬리는 지난 자리, 빈 날은 끊는다', () => {
    expect(seriesAt([99, 99.5], 0.5)).toBeCloseTo(99.25);
    expect(seriesAt([99.5, null, 101], 1.5)).toBeNull();
    const build = sceneOf(view, at(3), 20, 'KRW_100M', new Set(), 3);
    const tail = build.scene.items.find((s) => s.key === 'S:IT')?.tail;
    expect(tail).toEqual([{ x: -1, y: 0.5 }, { x: -0.5, y: 1 }, null]);
    // 범위는 공개 구간 전체 값(재생 중 축 고정).
    expect(build.scene.dom).toBeTruthy();
    expect(sceneOf(view, at(0), 20, 'KRW_100M', new Set(), 3).scene.dom).toEqual(build.scene.dom);
  });

  it('원 색은 그 세션의 서버 사분면(대표님 2026-10-10) — 창 보기에는 사분면 코드가 없다', () => {
    expect(sceneOf(view, at(3), 20, 'KRW_100M', new Set(), 3).scene.items.find((s) => s.key === 'S:IT')?.quad).toBe('WEAK');
    expect(sceneOf(view, at(1), 20, 'KRW_100M', new Set(), 3).scene.items.find((s) => s.key === 'S:IT')?.quad).toBe('IMPR');
    expect(sceneOf(view, axes, 20, 'KRW_100M', new Set(), 0).scene.items.every((s) => s.quad === undefined)).toBe(true);
  });
});

describe('분기 펀드 포지셔닝 축(plan/UI.md §26.4)', () => {
  // 서버 섹터 점을 축 단위로만 옮긴 계열 — x = 비중 변화 %p, y = 가격 뺀 순매수 %, 첫 분기는 직전 없음.
  const it2: FundSeries = { x: [null, 1.2], y: [null, 0.61], value: [9e12, 9.4e12], xWhy: ['비교할 직전 분기 없음(첫 분기)', null], yWhy: ['비교할 직전 분기 없음(첫 분기)', null] };
  const view = attachFund(levelView(doc, ROOT), new Map([['IT', it2]]));
  const at = (t: number) => ({ long: 60, short: 20, fund: { t, quarters: ['2026q1', '2026q2'] } });

  it('섹터 id 로만 붙이고, 없는 섹터는 표에 없다고', () => {
    const itItem = view.items.find((i) => i.id === 'IT');
    const fin = view.items.find((i) => i.id === 'FIN');
    expect(itItem?.fund).toBe(it2);
    expect(fin?.fund).toBeNull();
    if (!fin) throw new Error('FIN');
    expect(coordBlank(fin, at(1), 'x')).toBe('분기 펀드 포지셔닝 표에 없는 섹터');
  });

  it('좌표 = 그 분기 서버 값, 첫 분기는 값 없음과 그 까닭, 글자 단위는 x %p · y %', () => {
    const itItem = view.items.find((i) => i.id === 'IT');
    if (!itItem) throw new Error('IT');
    expect(coords(itItem, at(1))).toEqual({ x: 1.2, y: 0.61 });
    expect(coords(itItem, at(0))).toEqual({ x: null, y: null });
    expect(coordBlank(itItem, at(0), 'y')).toContain('첫 분기');
    expect(coordText(1.2, at(1), 'x')).toBe('+1.2%p');
    expect(coordText(0.61, at(1), 'y')).toBe('+0.61%');
    expect(streakAt(itItem, at(1))).toBeNull();
  });

  it('사분면은 부호를 말로 옮길 뿐(판정 이름 없음), 색은 비중 변화 부호', () => {
    expect(quadrantWords('LEAD', at(1)).name).toBe('비중↑ 순매수');
    expect(quadrantWords('LAG', at(1)).sub).toContain('순매도');
    const scene = sceneOf(view, at(1), 20, 'KRW_100M', new Set(), 1).scene;
    const s = scene.items.find((x) => x.key === 'S:IT');
    expect(s?.tone).toBe(1.2);
    expect(s?.quad).toBeUndefined();
    expect(s?.size).toBe(9.4e12);
    expect(scene.axisNames).toEqual({ x: '비중 변화', y: '가격 뺀 순매수' });
  });
});
