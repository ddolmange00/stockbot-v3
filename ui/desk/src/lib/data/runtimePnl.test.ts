/**
 * `ui.runtime_pnl.v1` 가드 — 생산자 골든(국장 · 미장 모의, 토스 국장)을 봉투째 통과시키고, 빈 날 · 빈 기간은 null + 사유(0 이 아니다),
 * 곡선은 서버 묶음 그대로(시작점 = 개설 금액), 판매수익은 서버 일 · 월 목록 그대로인지 본다.
 */
import { describe, expect, it } from 'vitest';
import { fixtureRuntime } from '../fixtures/index';
import { curvePoints, parseRuntimePnl, PNL_PERIODS, RESTORED_CLOSE } from './runtimePnl';

const env = (market: 'KR' | 'US', account: 'paper' | 'toss' = 'paper') => parseRuntimePnl(structuredClone(fixtureRuntime('a', { kind: 'pnl', market, account })));

describe('ui.runtime_pnl.v1 가드', () => {
  it('모의 국장 = 증권사 마감 기록 기준, 개설 금액이 곡선 시작', () => {
    const d = env('KR').data;
    expect(d.basis).toBe('BROKER_ACCOUNT_DAY');
    expect(d.baseline?.source).toBe('PAPER_OPENING_RECORD');
    const pts = curvePoints(d, 'day');
    expect(pts[0].value).toBe(Number(d.baseline!.amount));
    expect(pts.at(-1)!.provisional).toBe(true);
  });

  it('기록 없는 날 · 기간은 null + 사유', () => {
    const d = env('KR').data;
    expect(d.periods.week.change).toBeNull();
    // 이번 주 시작(지난주 마지막 마감 10-23)은 복원하지 못한 날 — 그 사유가 기간 사유로.
    expect(d.periods.week.change_blank_reason).toMatch(/그날 종가가 없어 마감을 복원하지 못함/);
    const gap = d.curve.day.find((p) => p.value === null)!;
    expect(gap.value_blank_reason).toBeTruthy();
  });

  it('지난 세션 복원 — 날마다 마감 기준, 복원 내역', () => {
    const d = env('KR').data;
    const day = (s: string) => d.days.find((x) => x.session === s)!;
    expect(d.close_bases).toContain(RESTORED_CLOSE);

    const rst = day('2026-10-21');
    expect(rst.close_basis).toBe(RESTORED_CLOSE);
    expect(rst.close_basis_text).toBe('증권사 체결 내역과 그날 종가로 복원');
    expect(rst.restored?.total).toBe(rst.close_total);
    expect(rst.restored?.prices[0]).toMatchObject({ symbol: '035720', qty: '1', close: '52000', bar_day: '2026-10-21' });
    expect(curvePoints(d, 'day').find((p) => p.label === '2026-10-21')?.restored).toBe(true);
    expect(curvePoints(d, 'day').find((p) => p.label === '2026-10-20')?.restored).toBe(false);
    expect(d.months[0].sessions_restored).toBe(1);

    // 복원하지 못한 날 = null + 사유(0 이 아니다).
    const miss = day('2026-10-23');
    expect(miss.close_total).toBeNull();
    expect(miss.close_basis).toBeNull();
    expect(miss.close_total_blank_reason).toMatch(/그날 종가가 없어 마감을 복원하지 못함/);
    // 복원하지 못한 날도 채운 값(현금)과 빠진 값(보유 평가 — 종가 없는 종목을 적은 사유)을 싣는다.
    expect(miss.restored?.cash).toBe('99965694');
    expect(miss.restored?.total).toBeNull();
    expect(miss.restored?.holdings_value).toBeNull();
    expect(miss.restored?.holdings_value_blank_reason).toMatch(/035720/);
    // 보유 종목은 종가가 없어도 목록에 — 수량과 종가 없음의 사유(symbol 없이 instrument_id 만 오는 행).
    expect(miss.restored?.prices).toEqual([
      { symbol: '035720', qty: '1', close: null, close_blank_reason: expect.stringMatching(/그 세션 일봉 없음/), bar_day: null },
    ]);
  });

  it('기준 칸이 없는 옛 응답도 읽는다(null)', () => {
    const raw = structuredClone(fixtureRuntime('a', { kind: 'pnl', market: 'KR', account: 'paper' })) as { data: { days: Record<string, unknown>[]; close_bases?: unknown } };
    delete raw.data.close_bases;
    for (const x of raw.data.days) for (const k of ['close_basis', 'close_basis_text', 'fees_basis', 'fees_restored', 'restored']) delete x[k];
    const d = parseRuntimePnl(raw).data;
    expect(d.close_bases).toEqual([]);
    expect(d.days.every((x) => x.close_basis === null && x.restored === null && x.fees_restored === null)).toBe(true);
  });

  it('판매수익 = 서버 일 · 월 목록 그대로(정민님 10-29 토스 판매수익 레퍼런스 — 하루에 나눠 판 것은 종목 한 줄)', () => {
    const d = env('KR').data;
    expect(d.sales).not.toBeNull();
    const days = d.sales!.days;
    expect(days.length).toBeGreaterThan(0);
    // 최신 날 먼저, 날마다 종목 줄 — 한 종목은 하루에 한 줄.
    expect([...days.map((x) => x.session)].sort().reverse()).toEqual(days.map((x) => x.session));
    for (const day of days) {
      const ids = day.instruments.map((r) => r.instrument_id);
      expect(new Set(ids).size).toBe(ids.length);
    }
    expect(d.sales!.months[0].month).toBe(days[0].session.slice(0, 7));
  });

  it('판매수익이 없는 응답(토스 · 옛 서버) = null + 사유', () => {
    const d = env('KR', 'toss').data;
    expect(d.sales).toBeNull();
    expect(d.sales_blank_reason).toBeTruthy();
  });

  it('토스 = 표본 기준, 개설 기록 없음(null) · 입출금 섞임 표시', () => {
    const d = env('KR', 'toss').data;
    expect(d.basis).toBe('TOSS_PNL_SAMPLE');
    expect(d.baseline).toBeNull();
    expect(d.flows_unknown).toBe(true);
  });

  it('미장 모의도 같은 모양', () => {
    const d = env('US').data;
    expect(d.currency).toBe('USD');
    expect(d.periods.since_opening.from_total).toBe(d.baseline!.amount);
    // 마감 기록이 있는 날 · 오늘 진행 중은 잠정 까닭이 없다(null).
    expect(d.days.every((x) => x.provisional_reason === null)).toBe(true);
    expect(d.periods.since_opening.to_provisional_reason).toBeNull();
  });

  it('미장 마감 뒤 마감 기록 전 = 잠정 까닭(서버 사유 객체 → 문장, 10-28)', () => {
    const raw = structuredClone(fixtureRuntime('a', { kind: 'pnl', market: 'US', account: 'paper' })) as {
      data: { days: Record<string, unknown>[]; periods: Record<string, Record<string, unknown>> };
    };
    const cause = { code: 'NOT_READY', text: '미장 마감 기록 전 잠정값 — 2026-10-27 — 증권사 정산 전', reason_code: 'DESK_PNL_US_SETTLE_PENDING{session=2026-10-27}' };
    const last = raw.data.days.at(-1)!;
    last.provisional = true;
    last.provisional_reason = cause;
    raw.data.periods.since_opening.to_provisional_reason = cause;
    const d = parseRuntimePnl(raw).data;
    expect(d.days.at(-1)!.provisional_reason).toBe(cause.text);
    expect(d.periods.since_opening.to_provisional_reason).toBe(cause.text);
  });

  it('매매 일지 통계 = 서버 trade_stats 그대로 — 기간 집계의 실현은 그 기간 실현, 사람 로트는 셋업 칸이 비고 그 사유로 한 줄', () => {
    const d = env('KR').data;
    expect(d.account_id).toBe('KR-PAPER-1');
    const stats = d.stats!;
    expect(stats.unit).toBe('LOT_SELL_ORDER_SESSION');
    for (const id of PNL_PERIODS) expect(stats.periods[id].realized).toBe(d.periods[id].realized);
    const all = stats.periods.since_opening;
    expect(all.sales).toBe(3);
    expect(all.by_strategy?.[0]).toMatchObject({ strategy: 'HUMAN_MANUAL', sales: 3 });
    expect(all.by_setup?.[0]).toMatchObject({ setup: null, reason_code: 'DESK_PNL_SETUP_HUMAN_LOT', sales: 3 });
    expect(all.by_setup?.[0].setup_blank_reason).toMatch(/사람이 연 로트/);
    // 낙폭 = 개설 금액부터 마감 곡선, 값 없는 세션은 세고 건너뛴다(메우지 않음).
    expect(all.drawdown?.start).toBe('BASELINE');
    expect(all.drawdown?.sessions_unvalued).toBeGreaterThan(0);
    expect(all.drawdown?.unvalued_reason).toMatch(/그날 종가가 없어 마감을 복원하지 못함/);
    expect(stats.trades?.map((t) => t.instrument_id).sort()).toEqual(['000660', '005930', '035420']);
    expect(stats.trades?.every((t) => t.setup === null && t.setup_blank_reason !== null)).toBe(true);
  });

  it('토스 = 매도별 통계 · 낙폭 없음(빈 칸은 사유 문장)', () => {
    const m = env('KR', 'toss').data.stats!.periods.month;
    expect(m.win_rate).toBeNull();
    expect(m.why.win_rate).toMatch(/토스 실현손익/);
    expect(m.drawdown).toBeNull();
    expect(m.drawdown_blank_reason).toMatch(/입출금이 섞인 곡선/);
    expect(m.by_strategy).toBeNull();
    expect(m.groups_blank_reason).toBeTruthy();
  });

  it('통계 칸이 없는 옛 응답 = null + 사유', () => {
    const raw = structuredClone(fixtureRuntime('a', { kind: 'pnl', market: 'KR', account: 'paper' })) as { data: Record<string, unknown> };
    delete raw.data.trade_stats;
    const d = parseRuntimePnl(raw).data;
    expect(d.stats).toBeNull();
    expect(d.stats_blank_reason).toBe('서버가 매매 통계를 싣지 않음');
  });

  it('정정한 마감 = 정정 값 + 기록된 값 · 까닭(서버 close_restated · original · restatement, 10-28)', () => {
    const raw = structuredClone(fixtureRuntime('a', { kind: 'pnl', market: 'US', account: 'paper' })) as { data: { days: Record<string, unknown>[] } };
    const rec = raw.data.days.find((x) => x.close_basis === 'BROKER_ACCOUNT_DAY')!;
    rec.close_restated = true;
    rec.original = { close_total: '97655.1890', cash: '10336.5300', orderable: '7900.6300', read_at: '2026-10-27T20:00:15Z', source: 'US 합산' };
    rec.restatement = { no: 1, cash: '10962.6300', orderable: '10962.6300', approval: '정민님 2026-10-28 08:1x KST 승인', cause: '증권사 정산 전 마감 기록', applied_at: '2026-10-28T06:40:00Z' };
    const d = parseRuntimePnl(raw).data;
    const x = d.days.find((y) => y.session === rec.session)!;
    expect(x.close_restated).toBe(true);
    expect(x.original?.close_total).toBe('97655.1890');
    expect(x.restatement?.cause).toBe('증권사 정산 전 마감 기록');
    // 정정이 없는 날은 그대로(false · null).
    expect(d.days.filter((y) => y !== x).every((y) => !y.close_restated && y.original === null && y.restatement === null)).toBe(true);
  });
});
