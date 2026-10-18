/**
 * `ui.alert_feed.v1` 가드와 그리기 보조 — 견본(`fixtures/alertFeed.ts`)을 봉투에 싸서 계약 가드에 통과시키고, 두 시장 합치기 · 종 숫자 ·
 * 원인 줄 · 공백 줄이 서버 값만으로 정해지는지 본다.
 */
import { describe, expect, it } from 'vitest';
import { fixtureTopic } from '../fixtures/index';
import { ContractError } from './guard';
import { term } from '../glossary';
import {
  ALERT_KINDS,
  ALERT_TIERS,
  gapLines,
  mergeMarkets,
  newestAt,
  notifies,
  parseAlertFeed,
  sourceLines,
  tierTotals,
  unseenCount,
} from './alertFeed';

type Loose = Record<string, unknown> & { data: Record<string, unknown> };

const raw = (id: 'alertFeedKr' | 'alertFeedUs'): Loose => structuredClone(fixtureTopic('a', id)) as Loose;

describe('ui.alert_feed.v1 가드', () => {
  it('국장 견본 = 단계 순 · 접힌 체결 ×3 · 원인 줄 하나', () => {
    const env = parseAlertFeed(raw('alertFeedKr'));
    const d = env.data;
    expect(d.market).toBe('KR');
    expect(d.fold_window_sec).toBe(600);
    expect(d.groups.map((g) => g.tier)).toEqual([1, 1, 2, 2, 2, 3, 3, 4]);
    const fills = d.groups[0];
    expect(fills.kind).toBe('PROTECTIVE_SELL_FILLED');
    expect(fills.count).toBe(3);
    expect(fills.members.map((m) => m.state)).toEqual(['fill-kr-9c', 'fill-kr-9b', 'fill-kr-9a']);
    expect(fills.first_at).toBe('2026-10-16T01:20:06.000000Z');
    // 서버 사유 객체는 문장으로(reason.ts), 값 없는 칸은 why 에.
    const placed = d.groups[1].members[0];
    expect(placed.observed_at).toBeNull();
    expect(placed.why.observed_at).toContain('관측 시각 없음');
    expect(placed.link).toEqual({ drawer: 'runtimePosition', id: 'shadow-kr:lot-kr-1' });
    expect(sourceLines([d]).map((s) => s.name)).toEqual(['runner_observations']);
  });

  it('미장 견본 = 사건 없음은 사유와 함께, 실적 일정 원천 없음은 공백 줄', () => {
    const d = parseAlertFeed(raw('alertFeedUs')).data;
    expect(d.groups).toEqual([]);
    expect(d.newest_at).toBeNull();
    expect(d.newest_at_blank_reason).toContain('최근 7일');
    expect(d.gaps.some((g) => g.code === 'US_EARNINGS_SOURCE')).toBe(true);
  });

  it('모르는 종류 · count 와 다른 줄 수 = 계약 불일치', () => {
    const bad = raw('alertFeedKr');
    ((bad.data.groups as Record<string, unknown>[])[0] as Record<string, unknown>).kind = 'NEW_KIND';
    expect(() => parseAlertFeed(bad)).toThrow(ContractError);
    const short = raw('alertFeedKr');
    ((short.data.groups as Record<string, unknown>[])[0] as Record<string, unknown>).count = 2;
    expect(() => parseAlertFeed(short)).toThrow(ContractError);
  });
});

describe('그리기 보조(판정 없음)', () => {
  const kr = parseAlertFeed(raw('alertFeedKr')).data;
  const us = parseAlertFeed(raw('alertFeedUs')).data;

  it('두 시장 합치기 = 단계 → 최신 순, 합계는 서버 counts 의 합', () => {
    const merged = mergeMarkets([kr, us]);
    expect(merged.length).toBe(kr.groups.length);
    expect(merged.map((g) => g.tier)).toEqual([...merged.map((g) => g.tier)].sort((a, b) => a - b));
    expect(tierTotals([kr, us])).toEqual({ HOLDING_PROTECTION: 2, HOLDING_EVENT: 3, CANDIDATE: 2, INTEREST: 1 });
  });

  it('종 숫자 = 마지막으로 본 시각 뒤의 묶음 — 기준점이 없으면 0(부팅 때 울리지 않음)', () => {
    const merged = mergeMarkets([kr, us]);
    expect(unseenCount(merged, null)).toBe(0);
    expect(unseenCount(merged, newestAt(merged))).toBe(0);
    expect(unseenCount(merged, '2026-10-16T01:10:00.000000Z')).toBe(3);
    expect(merged.filter(notifies).map((g) => g.tier_code)).toEqual(['HOLDING_PROTECTION', 'HOLDING_PROTECTION', 'HOLDING_EVENT', 'HOLDING_EVENT', 'HOLDING_EVENT']);
  });

  it('공백 줄 = 같은 코드는 한 줄(두 시장), 미장만의 것은 미장', () => {
    const gaps = gapLines([kr, us]);
    expect(gaps.find((g) => g.code === 'MUTE_C11_T2_6')?.markets).toEqual(['KR', 'US']);
    expect(gaps.find((g) => g.code === 'US_EARNINGS_SOURCE')?.markets).toEqual(['US']);
  });

  it('용어집 — 종류 · 단계 · 공백 · 시각 근거 · 원천 상태 전부', () => {
    for (const kind of ALERT_KINDS) expect(term('alertKind', kind)?.known, kind).toBe(true);
    for (const tier of ALERT_TIERS) expect(term('alertTier', tier)?.known, tier).toBe(true);
    for (const g of gapLines([kr, us])) expect(term('alertGap', g.code)?.known, g.code).toBe(true);
    for (const basis of [
      'ORDER_SUBMITTED',
      'FILL_OCCURRED',
      'PM_DECISION',
      'CANDIDATE_DECISION',
      'CANDIDATE_CLOSED',
      'RUNNER_TICK',
      'LOT_ACTION_APPLIED',
      'FILING_LISTED',
      'FILING_ACCEPTED',
      'SCHEDULE_DAY',
    ]) {
      expect(term('alertAtBasis', basis)?.known, basis).toBe(true);
    }
    for (const status of ['OK', 'MISSING', 'UNREADABLE', 'NOT_CONFIGURED', 'NOT_SERVING', 'NOT_APPLICABLE', 'STALE']) {
      expect(term('alertSourceStatus', status)?.known, status).toBe(true);
    }
    for (const s of [...kr.sources, ...us.sources]) expect(term('alertSource', s.name)?.known, s.name).toBe(true);
  });
});
