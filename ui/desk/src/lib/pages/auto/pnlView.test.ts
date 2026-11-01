/**
 * 수익(시안 B) 화면 글자 — 서버 집계를 단위 · 부호 · 이름표로만 옮기는지(값을 새로 셈하지 않음), 빈 칸은 서버 사유 그대로, 달력은 세션 ·
 * 휴장 · 범위 밖을 가르는지 본다. 집계 값 자체(승률 · 손익비 · 낙폭)는 Rust `pnl.rs` 시험이 손으로 센 표본으로 고정한다.
 */
import { describe, expect, it } from 'vitest';
import type { PnlData, PnlDay, PnlGroup, PnlStatsPeriod } from '../../data/runtimePnl';
import { calendarMonths, calendarWeeks, groupLines, kpiCells, moneyOf, pctOf } from './pnlView';

const tally = (patch: Partial<PnlStatsPeriod> = {}): PnlStatsPeriod => ({
  sales: 5,
  wins: 2,
  losses: 2,
  even: 1,
  realized: '100',
  win_rate: '40.00',
  avg: '20',
  avg_win: '200',
  avg_loss: '-150',
  payoff: '1.33',
  pct: '0.37',
  why: {},
  start: '2026-10-01',
  drawdown: {
    amount: '-220',
    pct: '-20.00',
    peak: '1100',
    peak_session: '2026-10-20',
    peak_is_start: false,
    trough: '880',
    trough_session: '2026-10-23',
    start: 'BASELINE',
    start_session: '2026-10-19',
    sessions: 6,
    sessions_unvalued: 1,
    unvalued_reason: '그날 종가가 없어 마감을 복원하지 못함 — 2026-10-22 035720',
    provisional: true,
    why: {},
  },
  drawdown_blank_reason: null,
  by_strategy: [],
  by_setup: [],
  groups_blank_reason: null,
  ...patch,
});

describe('숫자 여섯 — 서버 집계 그대로, 표본 수와 비용 기준을 함께', () => {
  it('승률 · 손익비 · 평균 이익/손실 · 최대 낙폭 · 실현 합계', () => {
    const cells = kpiCells(tally(), null, 'KRW', { trade_drawdown: '최대 낙폭 = …' });
    expect(cells.map((c) => c.label)).toEqual(['승률', '손익비', '평균 이익', '평균 손실', '최대 낙폭', '실현 합계']);
    const [win, payoff, avgWin, avgLoss, dd, realized] = cells;
    expect(win).toMatchObject({ value: '40.00%', sub: '2승 2패 1본전 · 5건' });
    expect(payoff).toMatchObject({ value: '1.33', sub: '이익 2건 · 손실 2건' });
    expect(avgWin).toMatchObject({ value: '+200원', tone: 'up', sub: '2건' });
    expect(avgLoss).toMatchObject({ value: '−150원', tone: 'down', sub: '2건' });
    expect(dd).toMatchObject({ value: '−20.00%', tone: 'down', sub: '−220원 · 값 없는 1세션 건너뜀' });
    expect(dd.tip).toContain('최고 1,100원(2026-10-20) → 최저 880원(2026-10-23)');
    expect(dd.tip).toContain('오늘 잠정 값 포함');
    expect(realized).toMatchObject({ value: '+100원', tone: 'up', sub: '수수료 · 세금 뺀 값 · 매도 5건' });
  });

  it('빈 칸 = 서버 사유(손실 없음 → 손익비 없음), 통계 묶음이 없으면 여섯 칸 모두 그 사유', () => {
    const noLoss = tally({ losses: 0, avg_loss: null, payoff: null, why: { avg_loss: '이 기간에 손실 매도가 없음 — 평균 손실 · 손익비를 내지 않음', payoff: '이 기간에 손실 매도가 없음 — 평균 손실 · 손익비를 내지 않음' } });
    const cells = kpiCells(noLoss, null, 'KRW', {});
    expect(cells[1]).toMatchObject({ value: null, why: expect.stringMatching(/손실 매도가 없음/) });
    expect(cells[3].value).toBeNull();
    const none = kpiCells(null, '서버가 매매 통계를 싣지 않음', 'USD', {});
    expect(none.every((c) => c.value === null && c.why === '서버가 매매 통계를 싣지 않음')).toBe(true);
    const flows = kpiCells(tally({ drawdown: null, drawdown_blank_reason: '입출금이 섞인 곡선이라 낙폭을 내지 않음' }), null, 'KRW', {});
    expect(flows[4]).toMatchObject({ value: null, why: '입출금이 섞인 곡선이라 낙폭을 내지 않음' });
  });

  it('미장 = USD, 부호 기호', () => {
    expect(moneyOf('USD')('-12.5', true)).toBe('−12.5 USD');
    expect(moneyOf('KRW')('1234567', true)).toBe('+1,234,567원');
    expect(pctOf('-4.17')).toBe('−4.17%');
    expect(pctOf('0.00', true)).toBe('0.00%');
  });
});

const group = (patch: Partial<PnlGroup>): PnlGroup => ({
  sales: 3,
  wins: 2,
  losses: 1,
  even: 0,
  realized: '300',
  win_rate: '66.67',
  avg: '100',
  avg_win: '200',
  avg_loss: '-100',
  payoff: '2.00',
  pct: '1.20',
  why: {},
  strategy: null,
  versions: [],
  setup: null,
  setup_blank_reason: null,
  reason_code: null,
  ...patch,
});

describe('전략 · 셋업별 줄 — 이름은 용어집, 셋업을 가르지 못한 줄은 서버 사유의 첫 마디', () => {
  it('전략 = 패키지 이름 + 판본, 셋업 = 플레이북 이름', () => {
    const [s] = groupLines([group({ strategy: 'S12_STRUCTURE_PULLBACK', versions: ['1.3.0', '1.4.0'] })], 'strategy', 'KRW');
    expect(s).toMatchObject({ name: '구조 눌림', sub: '판본 1.3.0 · 1.4.0', sales: '3건', winRate: '66.67%', realized: '+300원', avg: '+100원', realizedTone: 'up' });
    const [p] = groupLines([group({ setup: 'PB_PULL' })], 'setup', 'KRW');
    expect(p.name).toBe('스윙 눌림 분할 진입');
    const [x] = groupLines([group({ setup: null, reason_code: 'DESK_PNL_SETUP_NO_CARD{strategy=S04_SWING_BREAKOUT@1.0.0}', setup_blank_reason: '로트를 연 세션까지 러너 후보 기록에 이 전략 행이 없음 — S04_SWING_BREAKOUT@1.0.0' })], 'setup', 'KRW');
    expect(x).toMatchObject({ name: '로트를 연 세션까지 러너 후보 기록에 이 전략 행이 없음', sub: '셋업을 가르지 못함' });
    expect(x.tip).toMatch(/S04_SWING_BREAKOUT@1\.0\.0/);
  });
});

const day = (session: string, realized: string | null, sells: number | null): PnlDay =>
  ({ session, realized, realized_sells: sells, realized_blank_reason: realized === null ? '날짜를 모르는 매도가 있음' : null, provisional: false }) as unknown as PnlDay;

describe('날마다 실현 달력 — 평일 다섯 칸, 세션 · 휴장 · 범위 밖을 가른다', () => {
  const d = {
    days: [day('2026-10-19', '0', 0), day('2026-10-20', '0', 0), day('2026-10-21', '-200', 2), day('2026-10-23', '50', 1), day('2026-10-26', null, null)],
    sales: { days: [{ session: '2026-10-21', realized: '-200', pct: null, orders: 2, instruments: [{ instrument_id: '000660', symbol: '000660', name: 'SK하이닉스', realized: '-150', basis: null, pct: null, orders: 1, days: 1 }, { instrument_id: '005930', symbol: '005930', name: '삼성전자', realized: '-50', basis: null, pct: null, orders: 1, days: 1 }] }], months: [] },
  } as unknown as Pick<PnlData, 'days' | 'sales'>;

  it('10월: 1일(목) 앞은 빈 자리, 첫 세션 전 · 마지막 세션 뒤는 바깥, 사이의 빈 평일은 휴장', () => {
    expect(calendarMonths(d.days)).toEqual(['2026-10']);
    const weeks = calendarWeeks(d, '2026-10');
    expect(weeks[0].map((c) => c.kind)).toEqual(['outside', 'outside', 'outside', 'outside', 'outside']);
    expect(weeks[0][3].day).toBe(1);
    const third = weeks.find((w) => w.some((c) => c.date === '2026-10-19'))!;
    expect(third.map((c) => c.kind)).toEqual(['session', 'session', 'session', 'closed', 'session']);
    const sold = third[2];
    expect(sold).toMatchObject({ realized: '-200', tone: 'down', weight: 1, sells: 2, names: ['SK하이닉스', '삼성전자'] });
    expect(third[4]).toMatchObject({ realized: '50', tone: 'up', weight: 0.25 });
    // 매도 없는 세션은 0 · 색 없음, 실현이 빈 날은 그 사유.
    expect(third[0]).toMatchObject({ realized: '0', tone: null, sells: 0 });
    const blank = weeks.flat().find((c) => c.date === '2026-10-26')!;
    expect(blank).toMatchObject({ kind: 'session', realized: null, why: '날짜를 모르는 매도가 있음' });
    expect(weeks.flat().find((c) => c.date === '2026-10-30')?.kind).toBe('outside');
  });
});
