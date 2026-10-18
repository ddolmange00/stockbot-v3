/**
 * 펀드 · ETF 보유(N-PORT) 가드(plan/UI.md §26) — 8f 계획서(docs/research/2026-10-15-nport-analysis-models.md, 39b62ad79)의 예시 JSON 과
 * 생산자 골든 넷(rust/stock-filings/tests/fixtures/sec_nport/golden/ — `the_desk_goldens_are_the_models_answers` 가 모델 답 그대로 쓴다,
 * 손으로 고치지 않는다)을 데스크 봉투에 싸서 읽는다. 계약이 어긋나면(값과 없음이 함께 · 모르는 상태 · 까닭 없는 null) 짐작하지 않고 멈춘다.
 */
import { describe, expect, it } from 'vitest';
import { exactValue, isMissing, parseFundView, parseNportSectorFlow, parseOverlap, parseStockHolders } from './nport';
import { pctText, ratioPctText, sharesText, signedSharesText, tipOf, usdText } from '../pages/analysis/nportView';
import goldenHolders from '../../../../../rust/stock-filings/tests/fixtures/sec_nport/golden/stock_holders_avgo.json';
import goldenFund from '../../../../../rust/stock-filings/tests/fixtures/sec_nport/golden/fund_ipysx.json';
import goldenOverlap from '../../../../../rust/stock-filings/tests/fixtures/sec_nport/golden/fund_overlap_ipysx_ucagx.json';
import goldenSector from '../../../../../rust/stock-filings/tests/fixtures/sec_nport/golden/sector_flow.json';

// 생산자 문장(nport_models — 리드 2026-10-18 빈 칸 사유).
const DEBT_NO_ID = '채권(asset_cat DBT) — 종목 id 없음, CUSIP 키';
const NEW_HOLDING = '직전 보고에 없던 보유';
const FIRST_SEEN = '레이크에 이 펀드의 직전 보고 없음 — 처음 보임(직전 보고에 없던 새 보유와 다름)';
const EXITED = '최신 보고에 없는 보유 — 빠짐(직전 보고에는 있었음)';

const wrap = (schema: string, data: unknown) => ({
  schema,
  snapshot_id: 'a17a0000000000f1',
  generated_at: '2026-10-15T00:00:00Z',
  source: { kind: 'COMPOSITE', files: [] },
  data,
});

const holders = {
  schema: 'ui.nport_stock_holders.v1',
  market: 'US',
  instrument_id: 'US-000000015',
  as_of_ns: 1791900000000000000,
  lag: '가장 늦은 보고일 2026-07-31, 데이터셋 공개 2026-10-07. 보고일부터 공개까지 약 68일 늦은 자료입니다.',
  coverage_gaps: [],
  shares_outstanding: { value: { raw: 14840390000, scale: 0 }, basis: 'SEC_COMMON_OUTSTANDING', as_of: '2026-07-18', as_of_kind: 'SHARES_AS_OF', available_at_ns: 1785100000000000000 },
  summary: {
    holders: 1873,
    shares: { raw: 2911554210, scale: 0, n: 2301 },
    value_usd: { raw: 62145000000012, scale: 2, n: 2310 },
    pct_of_outstanding: { value: 0.1962 },
    top10_share: { value: 0.441 },
    hhi: { value: 612 },
    report_dates: { from: '2026-04-30', to: '2026-07-31' },
    latest_available_at_ns: 1791389601000000000,
    changes: { new: 41, added: 822, cut: 610, unchanged: 307, exited: 29, first_seen: 93 },
    net_shares_change: { raw: 18233100, scale: 0, n: 1739 },
  },
  funds_total: 1902,
  funds: [
    {
      holder_key: 'S000002277',
      holder_name: 'SPDR S&P 500 ETF TRUST',
      fund_instrument_id: 'US-000000018',
      ticker: 'SPY',
      status: 'ADDED',
      current: { report_date: '2026-06-30', filing_date: '2026-08-27', available_at_ns: 1791389601000000000, accession: '0000884394-26-001234', shares: { raw: 171882910, scale: 0, n: 1 }, value_usd: { raw: 3668441000000, scale: 2, n: 1 }, holdings_n: 1 },
      previous: { report_date: '2026-03-31', filing_date: '2026-05-28', available_at_ns: 1783000000000000000, accession: '0000884394-26-000777', shares: { raw: 170001200, scale: 0, n: 1 }, value_usd: { raw: 35010000000, scale: 0, n: 1 }, holdings_n: 1 },
      shares_change: { raw: 1881710, scale: 0, n: 2 },
      pct_of_outstanding: { value: 0.01158 },
      weight_in_fund: { value: 0.0692 },
    },
    {
      holder_key: 'S000011111',
      holder_name: 'EXAMPLE GROWTH FUND',
      fund_instrument_id: null,
      fund_instrument_id_blank_reason: { code: 'UNJUDGEABLE', text: '이 펀드 시리즈가 심볼 마스터 종목에 연결되지 않음', input: 'N-PORT 시리즈 → 펀드 종목 id', quality: '미해석' },
      ticker: null,
      ticker_blank_reason: { code: 'UNJUDGEABLE', text: '이 펀드 시리즈가 심볼 마스터 종목에 연결되지 않음', input: 'N-PORT 시리즈 → 펀드 종목 id', quality: '미해석' },
      status: 'EXITED',
      current: null,
      current_blank_reason: { code: 'NOT_APPLICABLE', text: EXITED },
      previous: { report_date: '2026-03-31', filing_date: '2026-05-29', available_at_ns: 1783000000000000000, accession: '0000000000-26-000001', shares: { raw: 120000, scale: 0, n: 1 }, value_usd: { raw: 26400000, scale: 0, n: 1 }, holdings_n: 1 },
      shares_change: { raw: -120000, scale: 0, n: 1 },
      pct_of_outstanding: { missing: 'NOT_HELD', detail: 'exited' },
      weight_in_fund: { missing: 'NOT_HELD', detail: 'exited' },
    },
  ],
  by_report_month: [{ report_month: '2026-06', holders: 1402, shares: { raw: 2101100000, scale: 0, n: 1700 }, value_usd: { raw: 44100000000000, scale: 2, n: 1702 } }],
};

const spy = {
  schema: 'ui.nport_fund.v1',
  market: 'US',
  fund_instrument_id: 'US-000000018',
  ticker: 'SPY',
  holder_key: 'nport_series:S000002277',
  holder_name: 'SPDR S&P 500 ETF TRUST',
  as_of_ns: 1791900000000000000,
  lag: '가장 늦은 보고일 2026-06-30, 데이터셋 공개 2026-10-07. 보고일부터 공개까지 약 99일 늦은 자료입니다.',
  report: { report_date: '2026-06-30', filing_date: '2026-08-27', available_at_ns: 1791389601000000000, accession: '0000884394-26-001234', net_assets_usd: { value: { raw: 5301234567890, scale: 0 } } },
  previous_report: { report_date: '2026-03-31', filing_date: '2026-05-28', available_at_ns: 1783000000000000000, accession: '0000884394-26-000777', net_assets_usd: { missing: 'NET_ASSETS_UNKNOWN', detail: "the filing's net assets are not in the lake" } },
  holdings_n: 504,
  top: [{ key: 'US-000000015', instrument_id: 'US-000000015', ticker: 'AAPL', issuer_name: 'Apple Inc', weight_pct: { raw: 692, scale: 2, n: 1 }, weight_pct_previous: { raw: 67, scale: 1, n: 1 }, value_usd: { raw: 3668441000000, scale: 2, n: 1 }, shares: { raw: 171882910, scale: 0, n: 1 }, unit: 'NS', asset_cat: 'EC', status: 'ADDED' }],
  top_weight_sum_pct: { raw: 3961, scale: 2, n: 25 },
  changes: { new: 3, added: 250, cut: 240, unchanged: 11, exited: 2, first_seen: 0 },
  movers: [
    {
      key: 'cusip:000000AA0',
      instrument_id: null,
      instrument_id_blank_reason: { code: 'UNJUDGEABLE', text: 'CUSIP 가 심볼 마스터 종목에 연결되지 않음(asset_cat EC) — CUSIP 키', input: 'N-PORT 발행사 식별자 → 종목 id', quality: '미해석' },
      ticker: null,
      ticker_blank_reason: { code: 'UNJUDGEABLE', text: 'CUSIP 가 심볼 마스터 종목에 연결되지 않음(asset_cat EC) — CUSIP 키', input: 'N-PORT 발행사 식별자 → 종목 id', quality: '미해석' },
      issuer_name: 'EXAMPLE CORP',
      weight_pct: { raw: null, scale: 0, n: 0 },
      weight_pct_blank_reason: { code: 'NOT_APPLICABLE', text: EXITED },
      weight_pct_previous: { raw: 12, scale: 2, n: 1 },
      value_usd: { raw: 1000000, scale: 0, n: 1 },
      shares: { raw: 5000, scale: 0, n: 1 },
      unit: 'NS',
      asset_cat: 'EC',
      status: 'EXITED',
    },
  ],
  missing: null,
};

const notFund = {
  schema: 'ui.nport_fund.v1',
  market: 'US',
  fund_instrument_id: 'US-000000015',
  ticker: 'AAPL',
  holder_key: null,
  holder_key_blank_reason: { ref: 'r1' },
  holder_name: null,
  holder_name_blank_reason: { ref: 'r1' },
  as_of_ns: 1791900000000000000,
  lag: '2026-10-08 기준 공개된 N-PORT 보고가 없습니다.',
  report: null,
  report_blank_reason: { ref: 'r1' },
  previous_report: null,
  previous_report_blank_reason: { ref: 'r1' },
  // 서버가 사유 사전으로 줄여 보낼 때(blank::intern_reasons) — 응답 입구가 풀어 문장으로.
  reason_dict: { r1: { code: 'NOT_APPLICABLE', text: '펀드가 아님 — 심볼 마스터가 다른 종류로 적음, N-PORT 를 읽지 않음' } },
  holdings_n: 0,
  top: [],
  top_weight_sum_pct: { raw: null, scale: 0, n: 0 },
  changes: { new: 0, added: 0, cut: 0, unchanged: 0, exited: 0, first_seen: 0 },
  movers: [],
  missing: { missing: 'NOT_A_FUND', detail: 'the symbol master states class STOCK, not a fund' },
};

const overlap = {
  schema: 'ui.nport_fund_overlap.v1',
  market: 'US',
  as_of_ns: 1791900000000000000,
  a: { fund_instrument_id: 'US-000000018', ticker: 'SPY', holder_name: 'SPDR S&P 500 ETF TRUST', report: spy.report, long_holdings_n: 503 },
  b: { fund_instrument_id: 'US-000000044', ticker: 'QQQ', holder_name: 'INVESCO QQQ TRUST, SERIES 1', report: { ...spy.report, report_date: '2026-07-31' }, long_holdings_n: 101 },
  weighted_overlap_pct: { value: { raw: 4412, scale: 2, n: 88 } },
  count_overlap: { value: 0.8713 },
  common_n: 88,
  common: [{ key: 'US-000000015', instrument_id: 'US-000000015', ticker: 'AAPL', issuer_name: 'Apple Inc', weight_a: { raw: 692, scale: 2, n: 1 }, weight_b: { raw: 881, scale: 2, n: 1 } }],
};

// 섹터 모델(§3, 8f 6fbf07a96 · 계획 049e9b37f) — 스키마대로 최소 한 벌(첫 분기 = 직전 없음, 둘째 분기 = 흐름).
const sector = {
  schema: 'ui.nport_sector_flow.v1',
  market: 'US',
  as_of_ns: 1791900000000000000,
  computed: { computed_on: '2026-10-08', available_at_ns: 1791389601000000000, source_revision: 'source=sec_nport/period=2026q3@4' },
  lag: '가장 늦은 보고일 2026-07-31, 데이터셋 공개 2026-10-07. 보고일부터 공개까지 약 68일 늦은 자료입니다.',
  coverage_gaps: [{ data_set: '2025q4', affects_report_dates_through: '2025-12-31' }],
  taxonomy: { file: 'config/atlas_taxonomy.v1.json', version: '1.1.0' },
  price_basis: 'IMPLIED_NPORT_VALUE_PER_SHARE',
  price_basis_text: '각 펀드가 그 보고에 적은 종목 가치 ÷ 주식 수',
  quarters: [
    { quarter: '2026q1', funds: 9800, panel_funds: 0, in_progress: false },
    { quarter: '2026q2', funds: 7100, panel_funds: 6600, in_progress: true },
  ],
  sectors: [
    {
      sector: 'TECH',
      name: '정보기술',
      points: [
        { quarter: '2026q1', value_usd: { raw: 9000000000000, scale: 0, n: 90000 }, share: { value: 0.31 }, share_change: { missing: 'NO_PREVIOUS_QUARTER', detail: 'first quarter' }, holders: 9100, instruments: 640, value_change: { missing: 'NO_PREVIOUS_QUARTER', detail: 'first quarter' }, flow_usd: { missing: 'NO_PREVIOUS_QUARTER', detail: 'first quarter' }, flow_pct: { missing: 'NO_PREVIOUS_QUARTER', detail: 'first quarter' }, panel_funds: 0, unpriced: 0, drivers: [] },
        { quarter: '2026q2', value_usd: { raw: 9400000000000, scale: 0, n: 71000 }, share: { value: 0.322 }, share_change: { value: 0.012 }, holders: 6900, instruments: 630, value_change: { value: { raw: 400000000000, scale: 0, n: 0 } }, flow_usd: { value: 52000000000 }, flow_pct: { value: 0.0061 }, panel_funds: 6500, unpriced: 12, drivers: [{ instrument_id: 'US-000000015', ticker: 'AAPL', flow_usd: 9100000000, shares_change: 41000000 }] },
      ],
    },
  ],
  unmapped: [{ quarter: '2026q2', value_usd: { raw: 120000000000, scale: 0, n: 900 }, instruments: 310 }],
  missing: null,
};

describe('N-PORT 가드(plan/UI.md §26)', () => {
  it('종목의 펀드 보유 — 요약 · 펀드 행 · 없는 값의 까닭을 그대로', () => {
    const d = parseStockHolders(wrap('ui.nport_stock_holders.v1', holders)).data;
    expect(d.summary.holders).toBe(1873);
    expect(d.summary.pct_of_outstanding.value).toBe(0.1962);
    expect(d.summary.changes.first_seen).toBe(93);
    expect(isMissing(d.shares_outstanding)).toBe(false);
    expect(d.funds[0]).toMatchObject({ ticker: 'SPY', status: 'ADDED' });
    expect(exactValue(d.funds[0].current?.shares)).toBe(171882910);
    expect(d.funds[1].current).toBeNull();
    expect(d.funds[1].pct_of_outstanding).toEqual({ value: null, missing: 'NOT_HELD', detail: 'exited' });
    expect(d.funds_total).toBe(1902);
    // null 칸의 까닭 — {code, text} 는 응답 입구에서 문장이 되고, 값이 있는 칸은 사유 없음.
    expect(d.funds[1].current_blank_reason).toBe(EXITED);
    expect(d.funds[1].fund_instrument_id_blank_reason).toBe('이 펀드 시리즈가 심볼 마스터 종목에 연결되지 않음');
    expect(d.funds[0].ticker_blank_reason).toBeNull();
    expect(d.funds[0].previous_blank_reason).toBeNull();
  });

  it('ETF 구성 · 펀드 아님 · 겹침', () => {
    const f = parseFundView(wrap('ui.nport_fund.v1', spy)).data;
    expect(exactValue(f.top[0].weight_pct)).toBe(6.92);
    expect(exactValue(f.movers[0].weight_pct)).toBeNull();
    expect(f.previous_report?.net_assets_usd.missing).toBe('NET_ASSETS_UNKNOWN');
    expect(f.movers[0].weight_pct_blank_reason).toBe(EXITED);
    expect(f.movers[0].instrument_id_blank_reason).toBe('CUSIP 가 심볼 마스터 종목에 연결되지 않음(asset_cat EC) — CUSIP 키');
    expect(f.top[0].weight_pct_blank_reason).toBeNull();
    const nf = parseFundView(wrap('ui.nport_fund.v1', notFund)).data;
    expect(nf.missing?.missing).toBe('NOT_A_FUND');
    expect(nf.report).toBeNull();
    expect(nf.report_blank_reason).toBe('펀드가 아님 — 심볼 마스터가 다른 종류로 적음, N-PORT 를 읽지 않음');
    expect(nf.holder_key_blank_reason).toBe(nf.report_blank_reason);
    const o = parseOverlap(wrap('ui.nport_fund_overlap.v1', overlap)).data;
    expect(exactValue(o.weighted_overlap_pct.value)).toBe(44.12);
    expect(o.count_overlap.value).toBe(0.8713);
    expect(o.b.report?.report_date).toBe('2026-07-31');
  });

  it('섹터 흐름 — 첫 분기의 없음 · 진행 중 분기 · 이끈 종목', () => {
    const s = parseNportSectorFlow(wrap('ui.nport_sector_flow.v1', sector)).data;
    expect(s.quarters.map((q) => q.in_progress)).toEqual([false, true]);
    const [q1, q2] = s.sectors[0].points;
    expect(q1.share_change.missing).toBe('NO_PREVIOUS_QUARTER');
    expect(q2.flow_pct.value).toBe(0.0061);
    expect(q2.drivers[0].ticker).toBe('AAPL');
    expect(s.taxonomy?.version).toBe('1.1.0');
    expect(q2.unpriced).toBe(12);
    expect(s.quarters[1].panel_funds).toBe(6600);

    // 계산이 아직 없으면 까닭과 빈 목록.
    const why = { code: 'UNJUDGEABLE', text: '그 시점까지 알 수 있는 N-PORT 섹터 계산 없음', input: 'nport_sector_flow 계산', quality: '없음' };
    const none = { ...sector, computed: null, computed_blank_reason: why, taxonomy: null, taxonomy_blank_reason: why, quarters: [], sectors: [], unmapped: [], missing: { missing: 'NO_SECTOR_COMPUTATION', detail: 'none knowable' } };
    const n = parseNportSectorFlow(wrap('ui.nport_sector_flow.v1', none)).data;
    expect(n.missing?.missing).toBe('NO_SECTOR_COMPUTATION');
    expect(n.computed).toBeNull();
    expect(n.computed_blank_reason).toBe('그 시점까지 알 수 있는 N-PORT 섹터 계산 없음');
    expect(s.computed_blank_reason).toBeNull();

    // 계열의 점이 분기와 어긋나면(한 분기 빠짐) 멈춘다 — 화면이 맞춰 끼우지 않는다.
    const short = structuredClone(sector);
    short.sectors[0].points = short.sectors[0].points.slice(1);
    expect(() => parseNportSectorFlow(wrap('ui.nport_sector_flow.v1', short))).toThrow();
  });

  it('2^53 을 넘는 정확한 수는 정수 문자열로도 읽는다(소수 9–12 자리 원문 — 8f 10-15)', () => {
    const big = structuredClone(spy);
    big.top[0].value_usd = { raw: '3668441000123456789', scale: 9, n: 1 } as never;
    const f = parseFundView(wrap('ui.nport_fund.v1', big)).data;
    expect(usdText(f.top[0].value_usd)).toBe('$3.67B');
    const bad = structuredClone(spy);
    bad.top[0].value_usd = { raw: '3.5e9', scale: 0, n: 1 } as never;
    expect(() => parseFundView(wrap('ui.nport_fund.v1', bad))).toThrow();
  });

  it('계약이 어긋나면 멈춘다 — 값과 없음이 함께 · 모르는 상태 · 다른 스키마', () => {
    const both = structuredClone(holders);
    both.summary.pct_of_outstanding = { value: 0.1, missing: 'X', detail: 'y' } as never;
    expect(() => parseStockHolders(wrap('ui.nport_stock_holders.v1', both))).toThrow();
    const odd = structuredClone(holders);
    odd.funds[0].status = 'DOUBLED';
    expect(() => parseStockHolders(wrap('ui.nport_stock_holders.v1', odd))).toThrow();
    expect(() => parseStockHolders(wrap('ui.nport_stock_holders.v1', { ...holders, schema: 'ui.nport_fund.v1' }))).toThrow();
  });

  it('사유는 칸이 null 일 때만 — 까닭 없는 null · 값 옆의 사유 · 빈 문장은 멈춘다', () => {
    const bare = structuredClone(holders) as unknown as { funds: Record<string, unknown>[] };
    delete bare.funds[1].current_blank_reason;
    expect(() => parseStockHolders(wrap('ui.nport_stock_holders.v1', bare))).toThrow();
    const extra = structuredClone(holders) as unknown as { funds: Record<string, unknown>[] };
    extra.funds[0].ticker_blank_reason = '값이 있는데 사유';
    expect(() => parseStockHolders(wrap('ui.nport_stock_holders.v1', extra))).toThrow();
    const blank = structuredClone(spy) as unknown as { movers: Record<string, unknown>[] };
    blank.movers[0].weight_pct_blank_reason = ' ';
    expect(() => parseFundView(wrap('ui.nport_fund.v1', blank))).toThrow();
    // 정확한 수의 raw 가 null 인 보유 비중도 같은 규칙(weight_pct_blank_reason).
    const noWhy = structuredClone(spy) as unknown as { movers: Record<string, unknown>[] };
    delete noWhy.movers[0].weight_pct_blank_reason;
    expect(() => parseFundView(wrap('ui.nport_fund.v1', noWhy))).toThrow();
  });

  // 생산자 골든 — 리드가 맥에서 다시 만든 뒤(STOCK_FILINGS_UPDATE_GOLDEN=1 … the_desk_goldens_are_the_models_answers) 성립하는 사실.
  it('생산자 골든 넷을 데스크 가드가 그대로 읽는다(빈 칸 사유 포함)', () => {
    const h = parseStockHolders(wrap('ui.nport_stock_holders.v1', goldenHolders)).data;
    expect(h.summary.holders).toBe(6);
    expect(h.funds).toHaveLength(6);
    expect(h.funds.every((f) => f.status === 'FIRST_SEEN')).toBe(true);
    expect(h.funds[0].previous).toBeNull();
    expect(h.funds[0].previous_blank_reason).toBe(FIRST_SEEN);
    expect(h.funds[0].shares_change_blank_reason).toBe(FIRST_SEEN);
    expect(h.funds[0].ticker).toBe('SOXL');
    expect(h.funds[0].ticker_blank_reason).toBeNull();

    const f = parseFundView(wrap('ui.nport_fund.v1', goldenFund)).data;
    expect(f.holdings_n).toBe(124);
    const debt = f.top.find((x) => x.key === 'cusip:46284VAQ4');
    expect(debt?.asset_cat).toBe('DBT');
    expect(debt?.instrument_id).toBeNull();
    expect(debt?.instrument_id_blank_reason).toBe(DEBT_NO_ID);
    expect(debt?.ticker_blank_reason).toBe(DEBT_NO_ID);
    const fresh = f.top.find((x) => x.key === 'cusip:925524AX8');
    expect(fresh?.status).toBe('NEW');
    expect(fresh?.weight_pct_previous).toBeNull();
    expect(fresh?.weight_pct_previous_blank_reason).toBe(NEW_HOLDING);
    const gone = f.movers.find((x) => x.key === 'cusip:35908MAD2');
    expect(gone?.status).toBe('EXITED');
    expect(gone?.weight_pct_blank_reason).toBe(EXITED);
    const resolved = f.top.find((x) => x.key === 'US-900000717');
    expect(resolved?.instrument_id_blank_reason).toBeNull();
    expect(tipOf(debt?.key, debt?.ticker_blank_reason)).toBe(`cusip:46284VAQ4 · ${DEBT_NO_ID}`);

    const o = parseOverlap(wrap('ui.nport_fund_overlap.v1', goldenOverlap)).data;
    expect(o.common_n).toBe(0);
    expect(o.weighted_overlap_pct.value).toBeNull();
    expect(o.weighted_overlap_pct.missing).toBe('NO_COMMON_HOLDINGS');
    expect(o.weighted_overlap_pct.detail).toContain('겹치는 보유 0건');
    expect(o.count_overlap.value).toBe(0);

    const s = parseNportSectorFlow(wrap('ui.nport_sector_flow.v1', goldenSector)).data;
    expect(s.missing).toBeNull();
    expect(s.computed_blank_reason).toBeNull();
    expect(s.sectors[0].sector).toBe('TECH');
    expect(s.sectors[0].points).toHaveLength(s.quarters.length);
  });

  it('글자 — 0–1 비율은 ×100, *_pct 는 그대로, 달러 배율 · 부호 주식 수', () => {
    expect(ratioPctText({ value: 0.1962, missing: null, detail: null })).toBe('19.62%');
    expect(ratioPctText({ value: null, missing: 'NOT_HELD', detail: 'exited' })).toBe('—');
    expect(pctText({ raw: 692, scale: 2, n: 1 })).toBe('6.92%');
    expect(usdText({ raw: 62145000000012, scale: 2, n: 2310 })).toBe('$621.45B');
    expect(usdText({ raw: null, scale: 0, n: 0 })).toBe('—');
    expect(sharesText({ raw: 2911554210, scale: 0, n: 1 })).toBe('2,911,554,210주');
    expect(signedSharesText({ raw: -120000, scale: 0, n: 1 })).toBe('−120,000주');
  });
});
