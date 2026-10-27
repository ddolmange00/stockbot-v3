/**
 * `ui.runtime_pnl.v1` 가드 — 생산자 골든(국장 · 미장 모의, 토스 국장)을 봉투째 통과시키고, 빈 날 · 빈 기간은 null + 사유(0 이 아니다),
 * 곡선은 서버 묶음 그대로(시작점 = 개설 금액), 달력은 그 달 날짜에 서버 일 행을 놓는지 본다.
 */
import { describe, expect, it } from 'vitest';
import { fixtureRuntime } from '../fixtures/index';
import { calendarWeeks, curvePoints, feeLines, monthsOf, parseRuntimePnl, RESTORED_CLOSE } from './runtimePnl';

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

  it('지난 세션 복원 — 날마다 마감 기준, 복원 내역, 증권사 0 수수료 옆에 수수료표 값', () => {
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

    // 증권사 마감 기록 날: 증권사 금일 제비용 0 · 모의 수수료표 460 을 나란히.
    const broker = day('2026-10-26');
    expect(broker.close_basis).toBe('BROKER_ACCOUNT_DAY');
    expect(feeLines(broker)).toEqual([
      { label: '증권사 금일 제비용', value: '0', why: null },
      { label: '모의 수수료표 계산', value: '460', why: null },
    ]);
    // 복원한 날의 수수료는 이미 수수료표 값 — 한 줄.
    expect(feeLines(rst)).toEqual([{ label: '모의 수수료표 계산', value: '522', why: null }]);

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

  it('월 수수료 — 증권사 합이 비면 사유, 그 옆에 수수료표 합(골든 10월 1,266원)', () => {
    const raw = structuredClone(fixtureRuntime('a', { kind: 'pnl', market: 'KR', account: 'paper' })) as { data: { months: Record<string, unknown>[] } };
    const oct = parseRuntimePnl(structuredClone(raw)).data.months[0];
    expect(oct.fees).toBeNull();
    expect(oct.fees_restored).toBe('1266');
    expect(feeLines(oct)).toEqual([
      { label: '수수료 · 세금', value: null, why: expect.stringMatching(/증권사가 그날 수수료를 적지 않음 — 2026-10-22/) },
      { label: '모의 수수료표 계산', value: '1266', why: null },
    ]);

    // 수수료표 합이 없는 옛 응답 = 한 줄.
    delete raw.data.months[0].fees_restored;
    delete raw.data.months[0].fees_restored_basis;
    expect(feeLines(parseRuntimePnl(structuredClone(raw)).data.months[0])).toHaveLength(1);

    // 못 낸 합 = null + 그 날을 적은 사유가 그 줄에.
    raw.data.months[0].fees_restored = null;
    raw.data.months[0].fees_restored_blank_reason = { code: 'NOT_READY', text: '그날 수수료를 계산하지 못함 — 2026-10-23' };
    expect(feeLines(parseRuntimePnl(raw).data.months[0])[1]).toEqual({ label: '모의 수수료표 계산', value: null, why: '그날 수수료를 계산하지 못함 — 2026-10-23' });
  });

  it('기준 칸이 없는 옛 응답도 읽는다(null)', () => {
    const raw = structuredClone(fixtureRuntime('a', { kind: 'pnl', market: 'KR', account: 'paper' })) as { data: { days: Record<string, unknown>[]; close_bases?: unknown } };
    delete raw.data.close_bases;
    for (const x of raw.data.days) for (const k of ['close_basis', 'close_basis_text', 'fees_basis', 'fees_restored', 'restored']) delete x[k];
    const d = parseRuntimePnl(raw).data;
    expect(d.close_bases).toEqual([]);
    expect(d.days.every((x) => x.close_basis === null && x.restored === null && x.fees_restored === null)).toBe(true);
  });

  it('달력 = 월요일 시작 7칸, 그 달 날짜에 서버 일 행', () => {
    const d = env('KR').data;
    const ym = monthsOf(d)[0];
    const weeks = calendarWeeks(d, ym);
    expect(weeks.every((w) => w.length === 7)).toBe(true);
    const cells = weeks.flat().filter((c) => c?.day);
    expect(cells.length).toBe(d.days.filter((x) => x.session.startsWith(ym)).length);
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
