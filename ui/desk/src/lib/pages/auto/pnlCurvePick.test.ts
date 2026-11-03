/**
 * 계좌 곡선 짚기(정민님 11-03 — "수익 변화차트 날짜가 차트 헤드에 안 뜸 · 손으로 눌렀을 때 과거 기록 안 보임"): 가로 자리 → 가장 가까운 점
 * (모든 점이 닿음), 짚은 점의 머리 줄 = 그날 날짜 · 총평가(서버 글자) · 곡선 시작(개설) 대비 정확한 변동, 기록 없는 점은 값 없이 서버 사유,
 * 머리 부품은 짚는 동안 그 점을, 놓으면 기간 요약을 그린다.
 */
import { render } from 'svelte/server';
import { describe, expect, it } from 'vitest';
import { curvePoints, parseRuntimePnl, type CurvePoint, type PnlPeriod } from '../../data/runtimePnl';
import { fixtureRuntime } from '../../fixtures/index';
import PnlCurveHead from './PnlCurveHead.svelte';
import { curvePick, moneyOf, pickHead, pickIndex } from './pnlView';

const usd = moneyOf('USD');

const pt = (label: string, text: string | null, patch: Partial<CurvePoint> = {}): CurvePoint => ({
  label,
  value: text === null ? null : Number(text),
  text,
  provisional: false,
  reason: text === null ? '그날 마감 기록 없음 — 증권사 마감 잔고가 기록되지 않은 날' : null,
  restored: false,
  sessionsRestored: 0,
  start: false,
  ...patch,
});

/** 개설 100,000 USD → 10-27 97,396.48 → 10-28 기록 없음 → 11-02 106,184.83(진행 중). */
const pts: CurvePoint[] = [
  pt('2026-10-20', '100000', { start: true }),
  pt('2026-10-27', '97396.48'),
  pt('2026-10-28', null),
  pt('2026-10-30', '99950.10', { restored: true }),
  pt('2026-11-02', '106184.83', { provisional: true }),
];

const span: PnlPeriod = {
  start: '2026-11-01',
  from_session: '2026-10-30',
  from_total: '99950.10',
  to_session: null,
  to_total: '106184.83',
  to_provisional: true,
  to_provisional_reason: null,
  from_basis: null,
  to_basis: null,
  change: '6184.83',
  change_blank_reason: null,
  change_pct: '6.78',
  realized: null,
  unrealized_change: null,
};

describe('pickIndex — 가로 자리 → 가장 가까운 점', () => {
  it('양 끝 · 가운데 · 곡선 밖은 끝 점으로 붙인다 — 모든 점이 닿는다', () => {
    // 폭 360, 여백 8 · 8, 점 5개 → 점 간격 86.
    expect(pickIndex(8, 360, 8, 8, 5)).toBe(0);
    expect(pickIndex(352, 360, 8, 8, 5)).toBe(4);
    expect(pickIndex(-40, 360, 8, 8, 5)).toBe(0);
    expect(pickIndex(900, 360, 8, 8, 5)).toBe(4);
    expect(pickIndex(8 + 86 * 2 + 30, 360, 8, 8, 5)).toBe(2);
    const seen = new Set<number>();
    for (let x = 0; x <= 360; x += 1) seen.add(pickIndex(x, 360, 8, 8, 5)!);
    expect([...seen].sort()).toEqual([0, 1, 2, 3, 4]);
  });

  it('점이 하나면 그 점, 없으면 null', () => {
    expect(pickIndex(100, 360, 8, 8, 1)).toBe(0);
    expect(pickIndex(100, 360, 8, 8, 0)).toBeNull();
    expect(pickIndex(Number.NaN, 360, 8, 8, 3)).toBeNull();
  });
});

describe('curvePick · pickHead — 짚은 점의 머리 줄', () => {
  it('그날 날짜 · 총평가(서버 글자) · 개설 대비 정확한 10진 변동', () => {
    const p = curvePick(pts, 1)!;
    expect(p).toMatchObject({ label: '2026-10-27', total: '97396.48', base: '개설', change: '-2603.52', pct: '-2.60' });
    expect(pickHead(p, usd)).toEqual({ label: '2026-10-27 총평가', value: '97,396.48 USD', tone: 'down', sub: '개설 대비 −2,603.52 USD · −2.60%' });
    const up = pickHead(curvePick(pts, 4)!, usd);
    expect(up.label).toBe('2026-11-02 진행 중 총평가');
    expect(up.value).toBe('106,184.83 USD');
    expect(up.tone).toBe('up');
    expect(up.sub).toBe('개설 대비 +6,184.83 USD · +6.18%');
  });

  it('복원한 마감은 그렇다고, 기록 없는 날은 값 없이 서버 사유(0 이 아니다)', () => {
    expect(pickHead(curvePick(pts, 3)!, usd).sub).toBe('개설 대비 −49.90 USD · −0.05% · 복원한 마감');
    const gap = pickHead(curvePick(pts, 2)!, usd);
    expect(gap).toEqual({ label: '2026-10-28 총평가', value: '—', tone: null, sub: '그날 마감 기록 없음' });
  });

  it('시작점(개설)은 견줄 앞 점이 없어 변동 없이 개설 금액만', () => {
    const start = pickHead(curvePick(pts, 0)!, usd);
    expect(start).toEqual({ label: '2026-10-20 개설 총평가', value: '100,000 USD', tone: null, sub: null });
    expect(curvePick(pts, 9)).toBeNull();
  });

  it('생산자 골든(미장 모의)의 모든 점이 날짜와 서버 값을 그대로 말한다', () => {
    const d = parseRuntimePnl(structuredClone(fixtureRuntime('a', { kind: 'pnl', market: 'US', account: 'paper' }))).data;
    const all = curvePoints(d, 'day');
    expect(all.length).toBeGreaterThan(1);
    all.forEach((q, i) => {
      const p = curvePick(all, i)!;
      expect(p.label).toBe(q.label);
      expect(p.total).toBe(q.text);
      if (q.text === null) expect(p.why).toBeTruthy();
    });
  });
});

describe('PnlCurveHead — 폰 큰 숫자', () => {
  it('짚는 동안 = 그날 날짜 · 총평가 · 개설 대비', () => {
    const { body } = render(PnlCurveHead, { props: { pick: curvePick(pts, 1), span, periodLabel: '이번 달', money: usd } });
    expect(body).toContain('2026-10-27 총평가');
    expect(body).toContain('97,396');
    expect(body).toContain('개설 대비 −2,603.52 USD · −2.60%');
    expect(body).not.toContain('이번 달 총평가 변동');
  });

  it('놓으면 = 고른 기간의 총평가 변동(서버 값)', () => {
    const { body } = render(PnlCurveHead, { props: { pick: null, span, periodLabel: '이번 달', money: usd } });
    expect(body).toContain('이번 달 총평가 변동');
    expect(body).toContain('+6,184');
    expect(body).toContain('+6.78% · 10-30 → 지금');
  });
});
