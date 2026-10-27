/**
 * `ui.runtime_pnl.v1` 가드 — 생산자 골든(국장 · 미장 모의, 토스 국장)을 봉투째 통과시키고, 빈 날 · 빈 기간은 null + 사유(0 이 아니다),
 * 곡선은 서버 묶음 그대로(시작점 = 개설 금액), 달력은 그 달 날짜에 서버 일 행을 놓는지 본다.
 */
import { describe, expect, it } from 'vitest';
import { fixtureRuntime } from '../fixtures/index';
import { calendarWeeks, curvePoints, monthsOf, parseRuntimePnl } from './runtimePnl';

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
    expect(d.periods.week.change_blank_reason).toMatch(/마감 계좌 기록이 없음/);
    const gap = d.curve.day.find((p) => p.value === null)!;
    expect(gap.value_blank_reason).toBeTruthy();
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
  });
});
