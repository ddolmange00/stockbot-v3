/**
 * 브리핑 · 오늘 단계(장전 · 장중 · 장마감) — 입력 = Rust 세션 골든(market_session_now_a · b)을 계약 가드에 통과시킨 값.
 * 단계는 고른 시장의 달력 상태만으로 정한다(화면 시계 없음).
 */
import { describe, expect, it } from 'vitest';
import { parseMarketSession } from '../../data/marketSession';
import { fixtureTopic } from '../../fixtures/index';
import { marketPhase } from './phase';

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
