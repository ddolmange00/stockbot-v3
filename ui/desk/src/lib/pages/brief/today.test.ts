/**
 * 브리핑 › 오늘 시안 A 그림 계산 — 타일 순서 · 작은 차트(종가 실선 / 지금 값 점선) · 수급 누적(빈 날은 잇지 않음).
 * 입력 = Rust 생산자 골든(지수 띠 now_a · 수급 now_a)을 계약 가드에 통과시킨 값, 골든에 없는 경우만 한 칸을 고친다.
 */
import { describe, expect, it } from 'vitest';
import { parseSectorFlow, type InvestorFlowRow } from '../../data/briefing';
import { parseIndexStrip, type IndexSparkPoint } from '../../data/contracts';
import { fixtureTopic } from '../../fixtures/index';
import { BRIEF_PHASES } from './phase';
import { flowGeom, flowLines, nightGaugeResting, secondRowItems, sparkCaption, sparkGeom, tileKeys, tileName, tilesOf } from './today';

const strip = () => parseIndexStrip(structuredClone(fixtureTopic('a', 'indexStrip'))).data;

/** 국장에만 속하는 지수 띠 항목 — 미장 세션 어디에도(타일 · 둘째 줄) 나오면 안 된다(정민님 11-03). */
const KR_ONLY = ['KOSPI', 'KOSDAQ', 'KR_NIGHT_FUTURES', 'KR200_PERP', 'KR_FEAR_GREED'];

describe('지수 타일 — 세션엔 그 시장 칸만(2026-11-03)', () => {
  it('미장 세션 = 미 넷 + 원/달러 · 어느 단계에도 국장 칸 없음', () => {
    const items = strip().items;
    // 골든에 국장 항목이 다 있어야 '빠졌다'가 뜻을 가진다.
    for (const k of KR_ONLY) expect(items.some((i) => i.key === k)).toBe(true);
    for (const phase of BRIEF_PHASES) {
      expect(tileKeys('US', phase)).toEqual(['US_SPY', 'US_QQQ', 'US_DIA', 'VIX', 'USDKRW']);
      const tiles = tilesOf(items, 'US', phase);
      expect(tiles.map(tileName)).toEqual(['S&P 500 (SPY)', '나스닥 100 (QQQ)', '다우 (DIA)', 'VIX', '원/달러']);
      expect(tiles.filter((t) => KR_ONLY.includes(t.key))).toEqual([]);
    }
    expect(secondRowItems(items, 'US')).toEqual([]);
  });

  it('국장 세션 = 국장 셋 + 원/달러, 장전에만 뒤에 밤사이 미 넷 · 둘째 줄 = 야간 심리 · perp', () => {
    const items = strip().items;
    expect(tilesOf(items, 'KR', 'pre').map(tileName)).toEqual(['코스피', '코스닥', 'K200 야간선물', '원/달러', 'S&P 500 (SPY)', '나스닥 100 (QQQ)', '다우 (DIA)', 'VIX']);
    expect(tileKeys('KR', 'live')).toEqual(['KOSPI', 'KOSDAQ', 'KR_NIGHT_FUTURES', 'USDKRW']);
    expect(tileKeys('KR', 'close')).toEqual(['KOSPI', 'KOSDAQ', 'KR_NIGHT_FUTURES', 'USDKRW']);
    expect(secondRowItems(items, 'KR').map((i) => i.key)).toEqual(['KR_FEAR_GREED', 'KR200_PERP']);
    expect(tileName({ key: 'NEW_ONE', label: '새 항목' })).toBe('새 항목');
  });

  it('야간 심리는 국장 주간 세션에 값이 없으면 쉰다(O-29 11-04 "— 가용 재료 0건") — 값이 있거나 세션 밖이면 아님', () => {
    const gate = '가용 재료 0건 — 점수를 중립(50)으로 강등하지 않는다.';
    expect(nightGaugeResting({ key: 'KR_FEAR_GREED', value: null, blank_reason: gate }, true)).toBe(true);
    expect(nightGaugeResting({ key: 'KR_FEAR_GREED', value: null, blank_reason: gate }, false)).toBe(false);
    expect(nightGaugeResting({ key: 'KR_FEAR_GREED', value: 95.9, blank_reason: null }, true)).toBe(false);
    expect(nightGaugeResting({ key: 'KR200_PERP', value: null, blank_reason: gate }, true)).toBe(false);
    // 생산자 멈춤 · 원천 오류는 쉼으로 덮지 않는다.
    expect(nightGaugeResting({ key: 'KR_FEAR_GREED', value: null, blank_reason: '원천 응답 없음' }, true)).toBe(false);
  });

  it('국장 주간 세션에는 야간선물 칸이 빠지고 나머지 순서는 그대로', () => {
    const items = strip().items;
    expect(tilesOf(items, 'KR', 'pre', ['KR_NIGHT_FUTURES']).map((t) => t.key)).toEqual(['KOSPI', 'KOSDAQ', 'USDKRW', 'US_SPY', 'US_QQQ', 'US_DIA', 'VIX']);
    expect(tilesOf(items, 'KR', 'live', ['KR_NIGHT_FUTURES']).map((t) => t.key)).toEqual(['KOSPI', 'KOSDAQ', 'USDKRW']);
  });
});

describe('작은 차트 — 종가 실선 · 지금 값 점선', () => {
  const pts = (vals: [number, 'CLOSE' | 'LIVE'][]): IndexSparkPoint[] => vals.map(([value, kind], i) => ({ date: `2026-09-${String(10 + i).padStart(2, '0')}`, value, kind }));

  it('골든 코스피(종가 셋 + 장중 값) → 실선은 종가 셋만, 점선이 끝 점으로 · 첫 점보다 높으면 상승', () => {
    const kospi = strip().items.find((i) => i.key === 'KOSPI')!;
    const g = sparkGeom(kospi.spark!.points, 120, 30)!;
    expect(g.closes).toBe(3);
    expect(g.line.split('L')).toHaveLength(3);
    expect(g.live).not.toBeNull();
    expect(g.end).toMatchObject({ x: 120, live: true });
    expect(g.dir).toBe('up');
    expect(sparkCaption(kospi)).toBe('코스피 09.18–09.22 세션 종가 3점 · 끝 점선 = 09.23 지금 값(장중) · data/state/kospi_index_history.json');
  });

  it('종가만이면 점선 없음 · 끝 점 = 마지막 종가 · 같은 값이면 평평 · 점 하나는 그리지 않음', () => {
    const g = sparkGeom(pts([[10, 'CLOSE'], [8, 'CLOSE'], [10, 'CLOSE']]), 100, 20)!;
    expect(g.live).toBeNull();
    expect(g.end.live).toBe(false);
    expect(g.dir).toBe('flat');
    // 가장 낮은 값이 아래 여백(높이 − 3), 가장 높은 값이 위 여백(3).
    expect(g.line).toBe('M0 3 L50 17 L100 3');
    expect(sparkGeom(pts([[10, 'CLOSE']]), 100, 20)).toBeNull();
  });

  it('작은 차트가 없는 항목(야간선물) = 설명 없음', () => {
    const night = strip().items.find((i) => i.key === 'KR_NIGHT_FUTURES')!;
    expect(sparkCaption(night)).toBeNull();
  });
});

describe('수급 누적 꺾은선 — 서버 하루 순매수를 날짜 순으로 누적', () => {
  const row = (date: string | null, f: number | null, i: number | null, p: number | null): InvestorFlowRow => ({
    date,
    foreign_net_qty: null,
    foreign_net_value: f,
    institution_net_qty: null,
    institution_net_value: i,
    individual_net_qty: null,
    individual_net_value: p,
    pension_net_qty: null,
    pension_net_value: null,
  });

  it('날짜 순 누적 · 날짜 없는 행 제외 · 빈 날부터는 잇지 않는다(0 으로 메우지 않음)', () => {
    const f = flowLines([row('2026-10-02', -10, 5, 5), row('2026-10-01', 4, -1, -3), row(null, 100, 100, 100), row('2026-10-05', -6, null, 2)]);
    expect(f.dates).toEqual(['2026-10-01', '2026-10-02', '2026-10-05']);
    expect(f.lines.map((l) => [l.label, l.values])).toEqual([
      ['외국인', [4, -6, -12]],
      ['기관', [-1, 4, null]],
      ['개인', [-3, 2, 4]],
    ]);
    const g = flowGeom(f, 200, 100)!;
    // 0 은 늘 범위 안 — 위 = 순매수 누적, 아래 = 순매도 누적.
    expect(g.lo).toBe(-12);
    expect(g.hi).toBe(4);
    expect(g.paths.find((p) => p.key === 'institution')!.d.split(' L')).toHaveLength(2);
    expect(g.paths.find((p) => p.key === 'institution')!.end?.value).toBe(4);
    expect(g.paths.find((p) => p.key === 'foreign')!.end).toMatchObject({ x: 200, value: -12 });
  });

  it('골든 국장 수급 — 보드마다 꺾은선이 선다(날짜 둘 이상)', () => {
    const sf = parseSectorFlow(structuredClone(fixtureTopic('a', 'sectorFlow'))).data;
    const boards = sf.investor_market?.boards ?? [];
    for (const b of boards) {
      const f = flowLines(b.rows);
      expect(f.lines).toHaveLength(3);
      if (f.dates.length >= 2) expect(flowGeom(f, 300, 120)).not.toBeNull();
    }
  });
});
