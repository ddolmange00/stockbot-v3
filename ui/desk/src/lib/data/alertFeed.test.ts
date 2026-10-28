/**
 * `ui.alert_feed.v1` 가드와 그리기 보조 — 생산자 골든(`rust/stock-host/tests/fixtures/runtime/golden/alert_feed_kr|us.json`)을 봉투에 싸서 계약 가드에 통과시키고, 두 시장 합치기 · 종 숫자 ·
 * 원인 줄이 서버 값만으로 정해지는지 본다.
 */
import { describe, expect, it } from 'vitest';
import { fixtureTopic } from '../fixtures/index';
import { ContractError } from './guard';
import { term } from '../glossary';
import {
  ALERT_KINDS,
  ALERT_TIERS,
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
  // 견본(손으로 쓴 것 · Rust 골든 surface_alert_feed.rs 어느 쪽이든)이 지켜야 하는 모양만 본다 — 원 id · 시각은 견본마다 다르다.
  it('국장 견본 = 단계 순 · 접힌 보호 체결(×N, 최신 먼저) · 원인 줄 하나', () => {
    const d = parseAlertFeed(raw('alertFeedKr')).data;
    expect(d.market).toBe('KR');
    expect(d.fold_window_sec).toBe(600);
    // ② 여덟 = 보유 005930 의 감축 매도 체결 · 악재 공시 대응 · 불타기 주문 · 뉴스 판정(첫 판정 악재) · 본절 손절 이동 · TP1 절반 손절선 · 악재 공시 · 실적 하루 전.
    // ③ 넷 = 시나리오 개정 · 무장(러너가 쓴 순간 — 000660) · 후보 탈락 · 워치에 오름. ④ 셋 = 열린 후보 000660 의 공시(끔) · 관심 목록(C10)만으로 들어온 035720 의 공시와 뉴스 판정(중립 → 악재).
    expect(d.groups.map((g) => g.tier)).toEqual([1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4]);
    const fills = d.groups.find((g) => g.kind === 'PROTECTIVE_SELL_FILLED');
    expect(fills?.count).toBeGreaterThanOrEqual(2);
    const at = fills?.members.map((m) => m.at ?? '') ?? [];
    expect(at).toEqual([...at].sort().reverse());
    expect(fills?.first_at).toBe(at[at.length - 1]);
    expect(fills?.last_at).toBe(at[0]);
    // 서버 사유 객체는 문장으로(reason.ts), 값 없는 칸은 why 에.
    const placed = d.groups.find((g) => g.kind === 'PROTECTIVE_SELL_PLACED')?.members[0];
    expect(placed?.observed_at).toBeNull();
    expect(placed?.why.observed_at).toContain('관측 시각 없음');
    expect(placed?.link.drawer).toBe('runtimePosition');
    for (const kind of [
      'TP1_HALF_STOP_SET',
      'BREAKEVEN_MOVE',
      'PYRAMID_ADD',
      'ADVERSE_ACTION',
      'ADVERSE_FILING',
      'EARNINGS_D1',
      'CANDIDATE_DROPPED',
      'CANDIDATE_ARMED',
      'SCENARIO_REVISED',
      'LIST_WATCH_ADDED',
      'FILING',
    ] as const) {
      expect(d.groups.some((g) => g.kind === kind), kind).toBe(true);
    }
    // 승급은 무장 줄의 같은 순간(따로 줄 없음) — 달력이 없는 배포라 승급이라고 말하지 않는다.
    expect(d.groups.some((g) => g.kind === 'LIST_PROMOTED')).toBe(false);
    const armed = d.groups.find((g) => g.kind === 'CANDIDATE_ARMED')?.members[0];
    expect(armed?.at_basis).toBe('RUNNER_TICK');
    expect(armed?.link.drawer).toBe('runtimeCandidate');
    expect(d.gaps.some((g) => g.code === 'ARM_INSTANT')).toBe(false);
    // 거래소 달력이 없는 배포(세션 마감에 워치로 돌아간 이동은 못 읽음) · 판정의 절반 넘게 규칙을 판정 못 한 거르개(경고) · 매수 1호가를 모르는 보유(손절선 근처 상태 그대로) · 뉴스 수집이 없는 후보 000660(이름 줄) — 원인 줄로.
    expect(sourceLines([d]).map((s) => s.name)).toEqual(['candidate_lists', 'junk_filter', 'sell_slots', 'company_news']);
  });

  it('C11 — 꺼 둔 ④ 묶음은 빠지지 않고 표시 · 집계된다, ①② 는 꺼지지 않는다', () => {
    const d = parseAlertFeed(raw('alertFeedKr')).data;
    const muted = d.groups.filter((g) => g.muted);
    expect(muted.map((g) => [g.kind, g.symbol])).toEqual([['FILING', '000660']]);
    // C10 — 관심 목록의 035720 공시는 ④ 로 들어오고 꺼져 있지 않다.
    expect(d.groups.find((g) => g.kind === 'FILING' && g.symbol === '035720')?.muted).toBe(false);
    expect(d.counts.INTEREST.muted).toBe(1);
    expect(d.counts.HOLDING_PROTECTION.muted).toBe(0);
    expect(d.groups.filter((g) => g.tier <= 2).every((g) => !g.muted)).toBe(true);
    // 끈 묶음은 종 숫자 · 브라우저 알림에서 빠진다(서버의 muted 그대로).
    expect(unseenCount(muted, '1970-01-01T00:00:00.000000Z')).toBe(0);
  });

  it('미장 견본 = ②③④ 줄(실행 경로가 없어 ① 없음 — ② 는 관리 기록 · 로트 메모, 국장과 같은 깊이) · 실적 일정 원천 없음은 공백 줄', () => {
    const d = parseAlertFeed(raw('alertFeedUs')).data;
    expect(d.groups.map((g) => g.kind)).toEqual(['BREAKEVEN_MOVE', 'TP1_HALF_STOP_SET', 'CANDIDATE_DROPPED', 'CANDIDATE_ARMED', 'LIST_WATCH_ADDED', 'FILING']);
    expect(d.counts.HOLDING_PROTECTION.groups).toBe(0);
    expect(d.counts.HOLDING_EVENT.groups).toBe(2);
    expect(d.gaps.some((g) => g.code === 'US_EARNINGS_SOURCE')).toBe(true);
  });

  it('공백 줄 문장에는 개발 참조가 없다 — 트랙 · 계약 이름은 owed_by(툴팁 근거)에만', () => {
    const DEV = /T\d\.\d|\bC1[01]\b|병합 뒤|runner_candidate_lists|ALERT_MUTE|human\.sqlite/;
    for (const id of ['alertFeedKr', 'alertFeedUs'] as const) {
      for (const g of parseAlertFeed(raw(id)).data.gaps) {
        expect(g.reason, g.code).not.toMatch(DEV);
        expect(g.owed_by.length, g.code).toBeGreaterThan(0);
      }
    }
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
    expect(merged.length).toBe(kr.groups.length + us.groups.length);
    expect(merged.map((g) => g.tier)).toEqual([...merged.map((g) => g.tier)].sort((a, b) => a - b));
    const totals = tierTotals([kr, us]);
    for (const t of ALERT_TIERS) expect(totals[t], t).toBe(kr.counts[t].groups + us.counts[t].groups);
    // ② = 국장 여덟(감축 체결 · 악재 공시 대응 · 불타기 · 뉴스 판정 · 본절 · TP1 절반 손절선 · 악재 공시 · 실적 하루 전) · 미장 둘(본절 · TP1 절반 손절선)
    // ③ = 두 시장 후보 탈락 · 무장 · 워치에 오름 하나씩과 국장 시나리오 개정 · ④ = 국장 공시 둘 · 국장 뉴스 판정 하나(035720 중립 → 악재) · 미장 공시 하나.
    expect(totals).toEqual({ HOLDING_PROTECTION: 2, HOLDING_EVENT: 10, CANDIDATE: 7, INTEREST: 4 });
  });

  it('종 숫자 = 마지막으로 본 시각 뒤의 묶음 — 기준점이 없으면 0(부팅 때 울리지 않음)', () => {
    const merged = mergeMarkets([kr, us]);
    expect(unseenCount(merged, null)).toBe(0);
    expect(unseenCount(merged, newestAt(merged))).toBe(0);
    // 가장 늦은 묶음 바로 전까지 본 것으로 하면 그 묶음(과 같은 시각의 묶음)만 새것.
    const newest = newestAt(merged) ?? '';
    const before = merged.filter((g) => g.last_at !== null && g.last_at < newest).map((g) => g.last_at ?? '');
    const seen = before.sort().at(-1) ?? null;
    expect(unseenCount(merged, seen)).toBe(merged.filter((g) => !g.muted && g.last_at !== null && seen !== null && g.last_at > seen).length);
    expect(unseenCount(merged, seen)).toBeGreaterThan(0);
    expect(merged.filter(notifies).map((g) => g.tier_code)).toEqual([...Array(2).fill('HOLDING_PROTECTION'), ...Array(10).fill('HOLDING_EVENT')]);
  });

  it('보유 종목 뉴스 판정은 악재로 바뀐 때만 브라우저 알림 — 호재 · 중립으로의 변화는 목록에만', () => {
    const held = mergeMarkets([kr, us]).find((g) => g.kind === 'HELD_NEWS_TONE');
    expect(held, '골든(재생성 뒤)에 보유 005930 첫 판정 악재').toBeDefined();
    if (!held) return;
    expect(notifies(held)).toBe(true);
    const as = (state: string) => ({ ...held, members: [{ ...held.members[0], state }, ...held.members.slice(1)] });
    expect(notifies(as('GOOD@2023-11-15'))).toBe(false);
    expect(notifies(as('NEUTRAL@2023-11-15'))).toBe(false);
    expect(notifies({ ...held, muted: true })).toBe(false);
  });

  it('용어집 — 종류 · 단계 · 공백 · 시각 근거 · 원천 상태 전부', () => {
    for (const kind of ALERT_KINDS) expect(term('alertKind', kind)?.known, kind).toBe(true);
    for (const tier of ALERT_TIERS) expect(term('alertTier', tier)?.known, tier).toBe(true);
    for (const g of [...kr.gaps, ...us.gaps]) expect(term('alertGap', g.code)?.known, g.code).toBe(true);
    for (const basis of [
      'ORDER_SUBMITTED',
      'ORDER_REFUSED',
      'FILL_OCCURRED',
      'PM_DECISION',
      'SCENARIO_READY',
      'SESSION_CLOSE',
      'LOT_NOTE',
      'CANDIDATE_CLOSED',
      'RUNNER_TICK',
      'LOT_ACTION_APPLIED',
      'FILING_LISTED',
      'FILING_ACCEPTED',
      'SCHEDULE_DAY',
      'NEWS_READ',
      'FEED_READ',
    ]) {
      expect(term('alertAtBasis', basis)?.known, basis).toBe(true);
    }
    for (const status of ['OK', 'MISSING', 'UNREADABLE', 'NOT_CONFIGURED', 'NOT_SERVING', 'NOT_APPLICABLE', 'STALE', 'WARN', 'UNSTATED']) {
      expect(term('alertSourceStatus', status)?.known, status).toBe(true);
    }
    for (const s of [...kr.sources, ...us.sources]) expect(term('alertSource', s.name)?.known, s.name).toBe(true);
  });
});

describe('공시 줄의 호재 · 악재 · 중립(FIX-1021 B6 (b) — 서버 tone)', () => {
  type Row = Record<string, unknown>;
  const rowsOf = (r: Loose) => (r.data.groups as { members: Row[] }[]).flatMap((g) => g.members);

  it('FILING · ADVERSE_FILING 줄의 tone 을 그대로 · 칸이 없는 줄은 null · 모르는 값은 계약 불일치', () => {
    const r = raw('alertFeedKr');
    const filing = rowsOf(r).find((m) => m.kind === 'FILING' || m.kind === 'ADVERSE_FILING')!;
    filing.tone = 'BAD';
    const d = parseAlertFeed(r).data;
    const rows = d.groups.flatMap((g) => g.members);
    expect(rows.find((m) => m.key === filing.key)?.tone).toBe('BAD');
    expect(rows.filter((m) => m.key !== filing.key && m.kind !== 'FILING' && m.kind !== 'ADVERSE_FILING').every((m) => m.tone === null)).toBe(true);
    filing.tone = 'POSITIVE';
    expect(() => parseAlertFeed(r)).toThrow(ContractError);
  });
});
