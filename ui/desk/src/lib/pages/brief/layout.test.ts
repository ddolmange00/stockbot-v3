/**
 * 2026-09-27 대표님 브리핑 배치 지시의 계약 — 입력은 Rust 생산자 골든(러너 원천 KR·US · 캘린더 · 지수 테이프 · 시장 맥락)을 계약
 * 가드에 통과시킨 값이다(손으로 쓴 예제 없음 — 골든에 없는 경우만 골든을 복제해 한 필드를 바꾼다).
 * - 보유: 평가 손익이 없으면 0 이 아니라 공백 사유 · 보유 0 건 = "보유 없음" · 전체 = 표시용 환산(원/달러), 모르는 쪽이 있으면 공백
 * - 수급: 국장 탭에서만(통합·미장 탭에는 없음)
 * - 일정 달력: 종류별 점(국장 실적 포함, 국장·미장 같은 깊이) · 날짜 팝업 목록 · [자세히 보기] 달 이동
 * - 공탐 구성 지표: 없는 값은 0 막대가 아니라 공백
 * - P-06 매크로: 해석 코드 = 사전 말 · 반응 = 표 + 각주 · 실적 원문 = 이름표·값
 */
import { describe, expect, it } from 'vitest';
import { parseCalendar } from '../../data/briefing';
import { parseIndexStrip, type IndexItem } from '../../data/contracts';
import { componentCell, fearGreedOf, fearGreedPart, parseMarketContext } from '../../data/market_context';
import { parseRuntimeAuto, type RuntimeAutoEnvelope } from '../../data/runtime';
import { fixtureTopic } from '../../fixtures/index';
import { boardAreas } from './board';
import { earningsEntries, interpValue, reactionCell, reactionTable, releaseReactionTable } from './calendar';
import { addDecimals, combinedPnl, marketHoldings } from './holdings';
import { DOT_LABEL, dayDotsLabel, dayItemLine, dayItems, monthDiff, monthDots } from './month';

type Loose = Record<string, any>;

const auto = (id: 'runtimeAutoKr' | 'runtimeAutoUs', patch?: (d: Loose) => void): RuntimeAutoEnvelope => {
  const raw = structuredClone(fixtureTopic('a', id)) as Loose;
  patch?.(raw.data);
  return parseRuntimeAuto(raw);
};
const usdkrw = (): IndexItem => parseIndexStrip(fixtureTopic('a', 'indexStrip')).data.items.find((i) => i.key === 'USDKRW')!;
const calendar = () => parseCalendar(fixtureTopic('a', 'calendar')).data;

describe('보유(G) — 러너 원천 그대로, 없는 손익을 0 으로 만들지 않는다', () => {
  it('골든 = 국장 보유 1(삼성전자 30주) · 골든엔 증권사 잔고 응답이 없어 보유 손익 없음 — 값 없음 + 서버 사유', () => {
    const kr = marketHoldings('KR', auto('runtimeAutoKr'))!;
    expect(kr.rows.value?.map((h) => [h.name, h.qty, h.pnl])).toEqual([['삼성전자', '30', null]]);
    expect(kr.pnl.value).toBeNull();
    expect(kr.pnl.reason).toMatch(/증권사 총평가금액을 찾을 곳 없음/);
    expect(kr.currency).toBe('KRW');
  });

  it('러너가 평가를 싣지 않으면 값 없음 + 서버 사유(0 아님)', () => {
    const kr = marketHoldings('KR', auto('runtimeAutoKr', (d) => {
      d.valuation = { ...d.valuation, unrealized_net: null, blank_reason: '기준가 없는 로트 1' };
      d.positions[0].valuation = { ...d.positions[0].valuation, unrealized_net: null };
    }))!;
    expect(kr.pnl).toEqual({ value: null, reason: '기준가 없는 로트 1' });
  });

  it('평가 생산자가 로트마다 손익을 실으면 그 합(10진 덧셈 — 반올림 없음), 계좌 합계가 있으면 그것이 먼저', () => {
    const us = marketHoldings('US', auto('runtimeAutoUs', (d) => {
      d.valuation = null;
      d.positions = [d.positions[0], { ...d.positions[0], position_id: 'US-ACCT-1:lot-us-2', lot_id: 'lot-us-2' }];
      d.positions[0].valuation = { ...d.positions[0].valuation, unrealized_net: '12.10' };
      d.positions[1].valuation = { ...d.positions[1].valuation, unrealized_net: '-0.3' };
    }))!;
    expect(us.pnl).toEqual({ value: '11.80', reason: null });
    const withTotal = marketHoldings('US', auto('runtimeAutoUs', (d) => {
      d.valuation = { ...d.valuation, unrealized_net: '5.00' };
    }))!;
    expect(withTotal.pnl).toEqual({ value: '5.00', reason: null });
  });

  it('로트 하나라도 손익이 없으면 합계를 만들지 않는다(일부 합 금지)', () => {
    const us = marketHoldings('US', auto('runtimeAutoUs', (d) => {
      d.valuation = null;
      d.positions = [d.positions[0], { ...d.positions[0], position_id: 'US-ACCT-1:lot-us-2', lot_id: 'lot-us-2' }];
      d.positions[0].valuation = { ...d.positions[0].valuation, unrealized_net: '12.10' };
    }))!;
    expect(us.pnl.value).toBeNull();
  });

  it('보유 0 건 = "보유 없음"(0원 아님) · 목록을 못 읽음(null) = 사유', () => {
    const empty = marketHoldings('KR', auto('runtimeAutoKr', (d) => (d.positions = [])))!;
    expect(empty.pnl).toEqual({ value: null, reason: '보유 없음' });
    const unread = marketHoldings('KR', auto('runtimeAutoKr', (d) => {
      d.positions = null;
      d.positions_blank_reason = 'runtime.sqlite 없음';
    }))!;
    expect(unread.rows).toEqual({ value: null, reason: 'runtime.sqlite 없음' });
    expect(unread.pnl.value).toBeNull();
  });

  it('통합 전체 = 국장 원 + 미장 USD × 원/달러(표시용) · 한쪽이라도 모르면 공백 · 둘 다 보유 없음이면 "보유 없음"', () => {
    const fx = usdkrw();
    expect(fx.value).toBe(1350.5);
    const kr = marketHoldings('KR', auto('runtimeAutoKr', (d) => (d.valuation = { ...d.valuation, unrealized_net: '1500' })));
    const us = marketHoldings('US', auto('runtimeAutoUs', (d) => (d.valuation = { ...d.valuation, unrealized_net: '-2.00' })));
    expect(combinedPnl(kr, us, fx).krw).toEqual({ value: Math.round(1500 - 2 * 1350.5), reason: null });
    const usUnknown = marketHoldings('US', auto('runtimeAutoUs', (d) => (d.valuation = null)));
    expect(combinedPnl(kr, usUnknown, fx).krw.value).toBeNull();
    expect(combinedPnl(kr, us, { ...fx, value: null }).krw.value).toBeNull();
    const noneKr = marketHoldings('KR', auto('runtimeAutoKr', (d) => (d.positions = [])));
    const noneUs = marketHoldings('US', auto('runtimeAutoUs', (d) => (d.positions = [])));
    expect(combinedPnl(noneKr, noneUs, fx).krw).toEqual({ value: null, reason: '보유 없음' });
    // 한쪽만 보유 0 건 = 그쪽은 정확히 0 — 환율 없이 다른 쪽만.
    expect(combinedPnl(kr, noneUs, null).krw).toEqual({ value: 1500, reason: null });
  });

  it('10진 덧셈은 자릿수를 맞추고 부호를 지킨다', () => {
    expect(addDecimals(['0.1', '0.2'])).toBe('0.3');
    expect(addDecimals(['-15000', '2500.25'])).toBe('-12499.75');
    expect(addDecimals(['-0.5', '0.25'])).toBe('-0.25');
  });
});

describe('보드 배치 — 수급은 국장 탭에서만', () => {
  it('미장 탭에는 수급 영역이 없고, 국장 탭은 후보 바로 뒤(TERDIEN 시안 폰 순서)', () => {
    expect(boardAreas('US')).not.toContain('flows');
    const kr = boardAreas('KR');
    expect(kr.indexOf('flows')).toBe(kr.indexOf('cands') + 1);
    expect(kr).toContain('night');
    expect(boardAreas('US')).not.toContain('night');
  });

  it('봇 칸은 없고, 한 열 순서는 요약 → 시장 → 보유(TERDIEN 시안 PhoneBrief)', () => {
    for (const m of ['KR', 'US'] as const) expect(boardAreas(m).slice(0, 3)).toEqual(['summary', 'market', 'side']);
  });
});

describe('일정 달력(E) — 종류별 점 · 날짜 팝업', () => {
  it('국장 실적(kr_earnings 행)이 미장과 같은 점으로 선다 — 10월 국장 = 지표 2 · 실적 2', () => {
    const dots = monthDots(calendar().rows, '2026-10', 'KR');
    expect([...dots.keys()]).toEqual(['2026-10-02', '2026-10-08', '2026-10-15', '2026-10-23']);
    expect(dots.get('2026-10-08')?.kinds).toEqual(['EARNINGS']);
    expect(dots.get('2026-10-02')?.kinds).toEqual(['MACRO']);
    expect(monthDots(calendar().rows, '2026-10', 'US').size).toBe(0);
  });

  it('한 날에 종류가 여럿이면 점도 여럿(지표 → 실적 순) · 국장·미장 밖 지표(ECB)는 두 탭 모두에 센다', () => {
    const sep = monthDots(calendar().rows, '2026-09', 'US');
    expect(sep.get('2026-09-24')).toEqual({ kinds: ['MACRO', 'EARNINGS'], counts: { MACRO: 2, EARNINGS: 1 }, total: 3 });
    expect(dayDotsLabel('2026-09-24', sep.get('2026-09-24'))).toBe('9월 24일 · 지표발표 2 · 실적발표 1');
    expect(dayDotsLabel('2026-09-01', undefined)).toBe('9월 1일 · 일정 없음');
  });

  it('날짜 팝업 = 그 날 행(서버 순서) "〈이름〉 실적발표 · 〈지표〉 지표발표"', () => {
    const items = dayItems(calendar().rows, '2026-10-08', 'KR');
    expect(items.map(dayItemLine)).toEqual(['삼성전자 실적발표']);
    expect(dayItems(calendar().rows, '2026-10-08', 'US')).toEqual([]);
    expect(DOT_LABEL.MACRO).toBe('지표발표');
  });

  it('[자세히 보기] 달 이동 = 오늘 달에서 그 날짜 달까지', () => {
    expect(monthDiff('2026-09', '2026-11')).toBe(2);
    expect(monthDiff('2026-09', '2025-12')).toBe(-9);
  });
});

describe('공탐 구성 지표 — 없는 값은 0 막대가 아니다', () => {
  const mc = parseMarketContext(fixtureTopic('a', 'marketContext')).data;

  it('골든 국장 = 풋/콜 · 정크본드 행이 없다 → 공백(값·막대 없음), 있는 지표는 값', () => {
    const pick = fearGreedOf(mc, 'KR')!;
    expect(componentCell(fearGreedPart(mc, 'KR', pick, 'put_call')).kind).toBe('gap');
    expect(componentCell(fearGreedPart(mc, 'KR', pick, 'junk_bond')).kind).toBe('gap');
    expect(componentCell(fearGreedPart(mc, 'KR', pick, 'momentum')).kind).toBe('value');
  });

  it('값 null · 품질 MISSING · NaN = 공백, 서버가 HEALTHY 로 보낸 0 은 값 0(화면이 결측을 추측하지 않는다)', () => {
    const base = fearGreedPart(mc, 'KR', fearGreedOf(mc, 'KR')!, 'momentum')!;
    expect(componentCell({ ...base, value: null }).kind).toBe('gap');
    expect(componentCell({ ...base, value: Number.NaN }).kind).toBe('gap');
    const missing = componentCell({ ...base, quality: 'MISSING', value: 0 });
    expect(missing).toEqual({ kind: 'gap', reason: '값 없음 — 생산자 품질 MISSING' });
    expect(componentCell({ ...base, quality: 'HEALTHY', value: 0 })).toEqual({ kind: 'value', value: 0, stale: base.stale });
    expect(componentCell(null).kind).toBe('gap');
  });
});

describe('P-06 매크로 팝업 — 원 코드·JSON 없이', () => {
  const cpi = () => calendar().rows.find((r) => r.id === 'US:BLS:CPI:2026-09-11')!;

  it('해석 코드 = 사전 말(모르는 코드는 원문), 규칙 판도 사전', () => {
    expect(interpValue('MATCHED_CONSENSUS', 'whatChanged')).toBe('예상 부합');
    expect(interpValue('CONFIRMED_RISK_OFF', 'confirmation')).toBe('위험회피 확인');
    expect(interpValue('T30M_OBSERVED', 'reaction')).toBe('발표 뒤 30분 관측');
    expect(interpValue('macro-interpretation.v1', 'policyVersion')).toBe('매크로 해석 규칙 1판');
    expect(interpValue('NEW_CODE', 'whatChanged')).toBe('설명이 아직 없는 값');
    expect(interpValue(null, null)).toBe('—');
  });

  it('반응 = 축 × 창 표(부호 있는 %) + 근거 각주 — 문자열 JSON 이 아니다', () => {
    const t = reactionTable(cpi().reaction)!;
    expect(t.windows).toEqual([5, 30]);
    expect(t.rows).toEqual([{ axis: 'us2y', label: '설명이 아직 없는 값', cells: [0.05, 0.08], gap: null }]);
    expect(t.notes).toEqual([{ axis: 'us2y', label: '설명이 아직 없는 값', text: 'futures' }]);
    expect(t.rows[0].cells.map(reactionCell)).toEqual(['+0.05%', '+0.08%']);
    expect(reactionCell(-0.4352)).toBe('−0.44%');
    expect(reactionCell(null)).toBe('—');
  });

  it('반응 축 사전 · 값 없는 축은 사유 행으로', () => {
    const t = reactionTable({
      windows_min: [5, 30],
      captured_at: null,
      basis: { US2Y: 'ZT=F 2년물 국채선물 가격 %변화 부호반전 — 수익률 방향 프록시(bp 아님)' },
      timeline: { NQ: { '5': -0.4352, '30': -0.6191 } },
      gaps: { BTC: '봉 없음' },
    })!;
    expect(t.rows.map((r) => [r.label, r.cells, r.gap])).toEqual([
      ['나스닥100 선물', [-0.4352, -0.6191], null],
      ['비트코인', [null, null], '봉 없음'],
    ]);
    expect(t.notes[0].label).toBe('미 2년물 금리 방향');
  });

  it('검증된 투영의 결측을 raw 반응으로 채우지 않고 측정 제한·단위를 그대로 보인다', () => {
    const table = releaseReactionTable({
      reaction_validation: { status_label: '일부 측정 근거만 충족', verification_limit: '원천 응답 독립 검증 미포함', reaction_captured_at_utc: '2026-10-01T13:00:00Z' },
      reactions: [{ axis: 'US2Y', label: '미국 2년물 방향 대리', basis: '국채선물 가격 변화율 부호반전(bp 아님)',
        windows: [{ minutes: 5, change_pct: 0, raw_value: 0 },
          { minutes: 30, change_pct: null, raw_value: -7, reason_label: '측정 단위 불일치' }] }],
    })!;
    expect(table.rows[0].cells).toEqual([0, null]);
    expect(table.rows[0].gap).toBe('측정 단위 불일치');
    expect(table.notes[0].text).toContain('bp 아님');
    expect(table.statusLabel).toBe('일부 측정 근거만 충족');
    expect(table.verificationLimit).toBe('원천 응답 독립 검증 미포함');
    expect(table.capturedAt).toBe('2026-10-01T13:00:00Z');
    expect(releaseReactionTable({ reaction_validation: {}, reactions: [] })?.capturedAt).toBeNull();
    expect(releaseReactionTable({ reaction_validation: { status_label: '측정 근거 확인 불가' }, reactions: [] })?.rows).toEqual([]);
    expect(releaseReactionTable(null)).toBeNull();
  });

  it('실적 원문 = 사전 이름표·값(국장 추정 근거 · 미장 발표 시점)', () => {
    const rows = calendar().rows;
    const sk = earningsEntries(rows.find((r) => r.id === 'KR:EARN:000660:2026-10-23')!.earnings!);
    expect(sk.map((e) => `${e.label}=${e.value}`)).toEqual(['날짜 근거=과거 공시 패턴으로 추정', '법정 제출 기한=2026-11-14', '추정 날짜=예', '추정 표본(과거 공시 수)=8']);
    const aapl = earningsEntries(rows.find((r) => r.id === 'US:EARN:AAPL:2026-09-24')!.earnings!);
    expect(aapl.find((e) => e.key === 'hour')?.value).toBe('장 마감 뒤');
    expect(aapl.find((e) => e.key === 'eps_estimate')?.value).toBe('1.62');
    // SB-52: 빈 칸의 사유는 그 칸 옆(why) — 사유 키는 따로 행이 아니다.
    const blank = earningsEntries({ eps_actual: null, eps_actual_blank_reason: '발표 전 — 실제값 없음', hour: 'amc' });
    expect(blank.map((e) => e.key)).toEqual(['eps_actual', 'hour']);
    expect(blank[0]).toMatchObject({ value: '—', why: '발표 전 — 실제값 없음' });
  });
});
