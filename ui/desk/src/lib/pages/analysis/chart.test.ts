/**
 * 차트 확대·이동 계산(2026-09-28 폰 피드백) — 핀치/휠의 기준점 고정, 끝 넘침 자르기, 가로/세로 판정, 기간 단추의 봉 수.
 */
import { describe, expect, it } from 'vitest';
import type { Bar, BreakMark } from '../../data/instrument';
import { breakLines, breakPlaces, clampWindow, compactCount, cutMarks, gestureAxis, panEnd, periodSpan, periodsFor, oscDecimals, priceBasisLine, priceRange, zoomWindow } from './chart';

const bar = (date: string, time?: string): Bar => ({ date, open: '1', high: '1', low: '1', close: '1', volume: 0, turnover: null, quality: 'HEALTHY', ...(time ? { time } : {}) });

function days(from: string, n: number): Bar[] {
  const out: Bar[] = [];
  const d = new Date(`${from}T00:00:00Z`);
  while (out.length < n) {
    const wd = d.getUTCDay();
    if (wd !== 0 && wd !== 6) out.push(bar(d.toISOString().slice(0, 10)));
    d.setUTCDate(d.getUTCDate() + 1);
  }
  return out;
}

describe('확대·이동', () => {
  it('확대하면 기준점 아래의 봉이 제자리에 남는다(가운데 기준 두 배 확대)', () => {
    const z = zoomWindow(500, { from: 100, to: 220 }, 0.5, 0.5);
    const w = clampWindow(500, z.end, z.span);
    expect(w).toEqual({ from: 130, to: 190 });
  });

  it('핀치 중심이 옮겨 가면 확대와 함께 이동한다 — 왼쪽 끝 봉을 오른쪽 끝으로', () => {
    const z = zoomWindow(500, { from: 200, to: 320 }, 0, 1, 1);
    expect(clampWindow(500, z.end, z.span)).toEqual({ from: 80, to: 200 });
  });

  it('축소는 전체 봉 수를, 확대는 최소 10봉을 넘지 않고, 끝을 넘은 창은 안으로 잘린다', () => {
    const out = zoomWindow(200, { from: 150, to: 200 }, 1, 10);
    expect(out.span).toBe(200);
    expect(clampWindow(200, out.end, out.span)).toEqual({ from: 0, to: 200 });
    const tight = zoomWindow(200, { from: 150, to: 200 }, 0.5, 0.01);
    expect(tight.span).toBe(10);
    expect(clampWindow(200, 1e9, 60)).toEqual({ from: 140, to: 200 });
  });

  it('가로 드래그: 오른쪽으로 끌면 과거 쪽 — 봉 폭 단위로 반올림', () => {
    expect(panEnd(200, 30, 3)).toBe(190);
    expect(panEnd(200, -31, 3)).toBe(210);
    expect(panEnd(200, 30, 0)).toBe(200);
  });

  it('가격 축: 확대한 창의 봉 기준 — 먼 참고 선(지지·저항·52주)은 축을 늘리지 않고, 러너 레벨은 3배 안이면 넣는다', () => {
    const bars = [100, 110].map((v) => ({ bar: bar('2026-09-01'), o: v, h: v + 5, l: v - 5, c: v, v: 0 }));
    // 봉 범위 95–115(폭 20): 참고 선 125 는 1/4(120) 밖 → 제외, 119 는 안 → 포함. 레벨 160 은 3배(175) 안 → 포함.
    const far = priceRange(bars, [], [125]);
    expect(far.hi).toBeCloseTo(115 + 20 * 0.04);
    const close = priceRange(bars, [], [119]);
    expect(close.hi).toBeCloseTo(119 + 24 * 0.04);
    expect(priceRange(bars, [160]).hi).toBeCloseTo(160 + 65 * 0.04);
  });

  it('방향 판정: 문턱 안 = 모름, 가로 우세 = 차트 이동, 세로 우세 = 페이지 스크롤', () => {
    expect(gestureAxis(3, 4)).toBe('pending');
    expect(gestureAxis(12, 5)).toBe('x');
    expect(gestureAxis(-5, 20)).toBe('y');
  });
});

describe('기간 단추', () => {
  it('일봉 = 마지막 거래일에서 달력 개월 수만큼(주말 없이 센 봉 수)', () => {
    const bars = days('2025-01-01', 600).filter((b) => b.date <= '2026-09-25');
    expect(bars.at(-1)!.date).toBe('2026-09-25');
    expect(periodsFor(bars)).toEqual(['3M', '6M', '1Y', 'ALL']);
    const firstOf = (p: '3M' | '6M' | '1Y') => bars[bars.length - periodSpan(bars, p)].date;
    expect(firstOf('3M')).toBe('2026-06-26');
    expect(firstOf('6M')).toBe('2026-03-26');
    expect(firstOf('1Y')).toBe('2025-09-26');
    expect(periodSpan(bars, 'ALL')).toBe(bars.length);
  });

  it('봉이 기간보다 짧으면 전부', () => {
    expect(periodSpan(days('2026-09-01', 20), '1Y')).toBe(20);
    expect(periodSpan([], '3M')).toBe(0);
  });

  it('분봉 = 마지막 N개 거래일의 봉', () => {
    const bars = ['2026-09-24', '2026-09-25', '2026-09-26'].flatMap((d) => ['09:00', '09:05', '09:10'].map((t) => bar(d, t)));
    expect(periodsFor(bars)).toEqual(['1D', '3D', '5D', 'ALL']);
    expect(periodSpan(bars, '1D')).toBe(3);
    expect(periodSpan(bars, '3D')).toBe(9);
    expect(periodSpan(bars, '5D')).toBe(9);
  });
});

describe('큰 하루 변동 표지(서버 break_marks → 봉 자리·설명 줄만)', () => {
  const bar = (date: string): Bar => ({ date, open: '1', high: '1', low: '1', close: '1', volume: 1, turnover: null, quality: 'HEALTHY' });
  const pending: BreakMark = { trade_date: '2026-06-02', row_ts: null, status: 'PENDING_VERIFICATION', text: '검증 대기 — 팩트체크 전', close_ratio: 0.559, verdict: null };
  const real: BreakMark = {
    trade_date: '2026-06-03', row_ts: null, status: 'VERIFIED_REAL_MOVE', text: '검증됨: 실제 시장 움직임', close_ratio: 1.9,
    verdict: { verdict: 'REAL_MOVE', verdict_id: 'v', evidence_url: 'https://example.com/a', evidence_kind: 'news', evidence_summary: 'trial result', confidence: 'HIGH', checker: 'A', checked_at: '2026-10-10T08:32:00Z', id_resolved_at: 'SESSION' },
  };
  it('일봉은 그 거래일 봉, 분봉은 그 세션 첫 분, 창 앞·없는 값은 그리지 않는다', () => {
    const daily = ['2026-06-01', '2026-06-02', '2026-06-03'].map(bar);
    expect(breakPlaces([pending, real], daily).map((p) => [p.index, p.mark.status])).toEqual([[1, 'PENDING_VERIFICATION'], [2, 'VERIFIED_REAL_MOVE']]);
    expect(breakPlaces([{ ...pending, trade_date: '2026-05-01' }], daily)).toEqual([]);
    expect(breakPlaces(null, daily)).toEqual([]);
    const minutes = ['2026-06-02', '2026-06-02', '2026-06-03'].map(bar);
    expect(breakPlaces([{ ...real, row_ts: 3000 }], minutes, [1000, 2000, 3000]).map((p) => p.index)).toEqual([2]);
  });
  it('설명 줄은 서버 글자 — 판정이 있으면 근거 요약·종류·신뢰도·주소, 검증 대기는 판정 줄 없음', () => {
    expect(breakLines(pending)).toEqual(['검증 대기 · 종가 비 0.559', '검증 대기 — 팩트체크 전']);
    expect(breakLines(real)).toEqual(['검증됨 · 종가 비 1.9', '검증됨: 실제 시장 움직임', 'trial result', 'news · 신뢰도 HIGH · 확인 2026-10-10', 'https://example.com/a']);
  });
  it('회사 교체(af IDENTITY_CHANGE) — 표지는 짧은 이름 + 서버 글자, 단절 표식은 서버 글자 그대로', () => {
    const identity: BreakMark = {
      trade_date: '2025-05-09', row_ts: null, status: 'VERIFIED_IDENTITY_CHANGE',
      text: '검증됨: 회사 교체 — 이 세션 앞 봉은 다른 증권(이어 그리지 않음)', close_ratio: 0.41, verdict: null,
    };
    expect(breakLines(identity)).toEqual(['회사 교체 · 종가 비 0.41', '검증됨: 회사 교체 — 이 세션 앞 봉은 다른 증권(이어 그리지 않음)']);
    const daily = ['2025-05-08', '2025-05-09'].map(bar);
    const cut = {
      trade_date: '2025-05-09', row_ts: null, reason: 'VERIFIED_IDENTITY_CHANGE',
      text: '팩트체크로 확인된 회사 교체 — 이 세션 앞의 봉은 다른 증권이라 잇지 않음', action_kind: null, ex_date: null,
    };
    expect(cutMarks([cut], daily)).toEqual([{ index: 1, date: '2025-05-09', text: '팩트체크로 확인된 회사 교체 — 이 세션 앞의 봉은 다른 증권이라 잇지 않음' }]);
  });
});

describe('가격 기준 단절 표식(서버 cuts → 봉 자리만)', () => {
  const bar = (date: string): Bar => ({ date, open: '1', high: '1', low: '1', close: '1', volume: 1, turnover: null, quality: 'HEALTHY' });
  const cut = (trade_date: string, row_ts: number | null = null) => ({ trade_date, row_ts, reason: 'UNEXPLAINED_BREAK', text: '설명되지 않는 단절', action_kind: null, ex_date: null });
  it('분봉은 서버가 준 row_ts 의 봉(단절 뒤 첫 분) — 거래일의 마지막 분이 아니다, 보이는 봉 앞이면 그리지 않는다', () => {
    const minutes = ['2026-09-01', '2026-09-02', '2026-09-02', '2026-09-02'].map(bar);
    const times = [1000, 2000, 2060, 3000];
    expect(cutMarks([cut('2026-09-02', 2000)], minutes, times).map((m) => m.index)).toEqual([1]);
    // 옛 서버(row_ts 없음)·시각 없음은 거래일 규칙.
    expect(cutMarks([cut('2026-09-02')], minutes, times).map((m) => m.index)).toEqual([3]);
    expect(cutMarks([cut('2026-09-02', 2000)], minutes).map((m) => m.index)).toEqual([3]);
    // 받은 첫 봉보다 앞선 단절(지난 쪽에 있음)은 그리지 않고, 첫 봉에 딱 맞으면 그 봉.
    expect(cutMarks([cut('2026-08-31', 500)], minutes, times)).toEqual([]);
    expect(cutMarks([cut('2026-09-01', 1000)], minutes, times).map((m) => m.index)).toEqual([0]);
  });
  it('일봉은 그 거래일 봉, 주봉은 그 거래일을 품은 기간 봉, 창 밖·없는 값은 그리지 않는다', () => {
    const daily = ['2026-09-01', '2026-09-02', '2026-09-03'].map(bar);
    expect(cutMarks([cut('2026-09-02')], daily)).toEqual([{ index: 1, date: '2026-09-02', text: '설명되지 않는 단절' }]);
    const weekly = ['2026-08-31', '2026-09-07', '2026-09-14'].map(bar);
    expect(cutMarks([cut('2026-09-09')], weekly).map((m) => m.index)).toEqual([1]);
    expect(cutMarks([cut('2026-08-01')], daily)).toEqual([]);
    expect(cutMarks(null, daily)).toEqual([]);
    expect(cutMarks([cut('2026-09-08'), cut('2026-09-09')], weekly).map((m) => m.index)).toEqual([1]);
  });
  it('기준 줄은 서버 글자 그대로, 이유가 있으면 붙이고 옛 서버는 줄 없음', () => {
    const basis = { code: 'UNREADABLE' as const, text: '가격 기준 미확인', policy: null, rule: null, as_of: null, lookahead_risk: null, migrated_volume_unverified: null, overlay_from: null, blank_reason: '원장 읽기 실패' };
    expect(priceBasisLine(basis)).toBe('가격 기준 미확인 — 원장 읽기 실패');
    expect(priceBasisLine(null)).toBeNull();
  });
});

describe('sub-pane axis text (owner 10-19)', () => {
  it('volume is a short integer unit, no decimals', () => {
    expect(compactCount(200_000_000, true)).toBe('2억');
    expect(compactCount(235_000_000, false)).toBe('235M');
    expect(compactCount(12_340, true)).toBe('1.23만');
    expect(compactCount(0, false)).toBe('0');
    expect(compactCount(-4_500_000, false)).toBe('−4.5M');
  });
  it('MACD decimals follow price digits and grow for small values', () => {
    expect(oscDecimals([[1500, -300, null]], 0)).toBe(0);
    expect(oscDecimals([[3.4, -1.2]], 2)).toBe(2);
    expect(oscDecimals([[0.0031, null]], 2)).toBe(5);
    expect(oscDecimals([[null]], 2)).toBe(2);
  });
});
