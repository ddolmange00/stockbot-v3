/**
 * 브리핑 · 오늘 단계(장전 · 장중 · 장마감) — 입력 = Rust 세션 골든(market_session_now_a · b)을 계약 가드에 통과시킨 값.
 * 단계는 고른 시장의 달력 상태만으로 정한다(화면 시계 없음).
 */
import { describe, expect, it } from 'vitest';
import { parseMarketSession } from '../../data/marketSession';
import { fixtureTopic } from '../../fixtures/index';
import { briefPhases, marketPhase, phaseDate } from './phase';

type Loose = Record<string, any>;
const session = (v: 'a' | 'b', patch?: (d: Loose) => void) => {
  const raw = structuredClone(fixtureTopic(v, 'marketSession')) as Loose;
  patch?.(raw.data);
  return parseMarketSession(raw).data;
};

describe('marketPhase — 고른 시장의 세션', () => {
  it('국장 정규장 = 장중(그날 정규장 구간을 함께 적는다)', () => {
    const p = marketPhase(session('a'), 'KR');
    expect(p.auto).toBe('live');
    expect(p.note).toMatch(/^국장 지금 장중 \(\d\d:\d\d–\d\d:\d\d\)$/);
  });

  it('미장 거래일 개장 전(CLOSED · 다음 전환 = 그날 첫 구간) = 장전, 마감 뒤(다음 전환 = 다음 날) = 장마감', () => {
    expect(marketPhase(session('a'), 'US').auto).toBe('close');
    const before = session('a', (d) => (d.markets[1].next = { at: d.markets[1].phases[0].from, state: 'PRE_OPEN' }));
    expect(marketPhase(before, 'US')).toEqual({ auto: 'pre', note: '미장 개장 전 · 다음 장전 04:00' });
  });

  it('국장 휴장일 = 장마감 + 달력 사유', () => {
    const p = marketPhase(session('b'), 'KR');
    expect(p.auto).toBe('close');
    expect(p.note).toContain('휴장일');
    expect(p.note).toContain('거래소 휴장일');
  });

  it('장후의 다음 전환 CLOSED 는 말로 — 코드 글자를 보이지 않는다(O-29 11-04 "다음 CLOSED 20:00")', () => {
    const after = session('a', (d) => {
      d.markets[1].state = 'AFTER_HOURS';
      d.markets[1].next = { at: d.markets[1].phases[d.markets[1].phases.length - 1].until, state: 'CLOSED' };
    });
    const note = marketPhase(after, 'US').note;
    expect(note).toContain('다음 장 닫힘');
    expect(note).not.toContain('CLOSED');
  });

  it('마감 뒤 CLOSED(다음 전환이 다음 날) = 장마감', () => {
    expect(marketPhase(session('b'), 'US').auto).toBe('close');
  });

  it('장후(AFTER_HOURS) = 장마감 · 장전 동시호가 = 장전', () => {
    expect(marketPhase(session('a', (d) => (d.markets[1].state = 'AFTER_HOURS')), 'US').auto).toBe('close');
    expect(marketPhase(session('a', (d) => (d.markets[0].state = 'OPEN_AUCTION')), 'KR').auto).toBe('pre');
  });

  it('세션 미상 = 자동 단계 없음 + 사유(닫힘으로 바꾸지 않는다)', () => {
    expect(marketPhase(null, 'KR', '연결 끊김')).toEqual({ auto: null, note: '국장 세션 판정 불가 — 연결 끊김' });
    const p = marketPhase(
      session('a', (d) => {
        d.markets[0].status = 'NOT_READY';
        d.markets[0].state = null;
        d.markets[0].blank_reason = '달력 없음';
      }),
      'KR',
    );
    expect(p).toEqual({ auto: null, note: '국장 세션 판정 불가 — 달력 없음' });
  });
});

describe('briefPhases — 머리 탭 단계(국장 장 끝나면 국장 = 장마감 · 미장 = 장전)', () => {
  const weekend = (d: Loose) => {
    for (const m of d.markets) {
      m.state = 'CLOSED';
      m.day = 'WEEKEND';
      m.day_reason = '주말 휴장';
      m.phases = [];
    }
    d.markets[0].next = { at: '2026-10-25T23:00:00Z', state: 'PRE_OPEN' };
    d.markets[1].next = { at: '2026-10-26T08:00:00Z', state: 'PRE_OPEN' };
  };

  it('국장 정규장 중 = 국장 장중 · 미장 장마감(지난 세션 결과)', () => {
    const p = briefPhases(session('a'));
    expect(p.KR.auto).toBe('live');
    expect(p.US.auto).toBe('close');
    expect(p.US.note).toContain('지난 미장 세션 결과');
  });

  it('주말 = 국장 장마감 · 미장 장전(다음 미장 세션 준비), 날짜 = 국장 마지막 거래일 · 미장 다음 세션 날짜', () => {
    const ms = session('a', weekend);
    const p = briefPhases(ms);
    expect(p.KR.auto).toBe('close');
    expect(p.US.auto).toBe('pre');
    expect(phaseDate(ms, 'KR', 'close', '2026-10-23')).toBe('10-23');
    expect(phaseDate(ms, 'US', 'pre', null)).toBe('10-26');
  });

  it('미장이 제 장전 · 장중이면 그대로, 세션 미상이면 자동 없음', () => {
    const live = session('a', (d) => {
      d.markets[0].state = 'CLOSED';
      d.markets[1].state = 'REGULAR';
    });
    expect(briefPhases(live).US.auto).toBe('live');
    expect(briefPhases(null, '연결 끊김').US.auto).toBeNull();
  });
});
