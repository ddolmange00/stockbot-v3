/**
 * ui.market_session.v1 계약 가드 · 세션 칩 풀이 — 입력은 Rust 생산자 골든(rust/stock-host/tests/fixtures/market_session/golden,
 * surface_market_session.rs 가 거래소 달력 표로 계산한 값)을 봉투에 싼 것이다(손으로 쓴 예제 없음).
 */
import { describe, expect, it } from 'vitest';
import afterMarket from '../../../../../rust/stock-host/tests/fixtures/market_session/golden/market_session_after_market.json';
import csat from '../../../../../rust/stock-host/tests/fixtures/market_session/golden/market_session_csat.json';
import notReady from '../../../../../rust/stock-host/tests/fixtures/market_session/golden/market_session_not_ready.json';
import { fixtureTopic, goldenEnvelope } from '../fixtures/index';
import { sessionChipLabel, sessionView } from '../shell/session';
import { ContractError } from './contracts';
import { krDaySession, parseMarketSession, sessionRow } from './marketSession';

type Loose = Record<string, any>;

const NOW_A = Date.parse('2026-09-23T03:02:00Z');
const NOW_B = Date.parse('2026-09-25T00:00:00Z');

const wrap = (golden: { data: unknown; files: { name: string; path: string; status: string; blank_reason: string | null }[] }): Loose =>
  structuredClone(goldenEnvelope('ui.market_session.v1', 'f1a0c3e5b7d90c05', '2026-09-23T03:02:00Z', golden)) as Loose;
const raw = (v: 'a' | 'b'): Loose => structuredClone(fixtureTopic(v, 'marketSession')) as Loose;

function contractPath(fn: () => unknown): string {
  try {
    fn();
  } catch (e) {
    if (e instanceof ContractError) return e.path;
    throw e;
  }
  throw new Error('ContractError 가 나지 않음');
}

describe('ui.market_session.v1 계약 가드', () => {
  it('생산자 골든 다섯(평일 · 휴장 · 수능일 · 장후 · 달력 없음)이 모두 통과한다', () => {
    for (const env of [raw('a'), raw('b'), wrap(csat), wrap(afterMarket), wrap(notReady)]) {
      const parsed = parseMarketSession(env).data;
      expect(parsed.markets.map((m) => m.market)).toEqual(['KR', 'US']);
    }
  });

  it('국장 주간 세션(정규장) = 야간선물을 빼는 때 · 장후 · 세션 모름 = 빼지 않음(정민님 11-01)', () => {
    expect(krDaySession(parseMarketSession(raw('a')).data)).toBe(true);
    expect(krDaySession(parseMarketSession(wrap(afterMarket)).data)).toBe(false);
    expect(krDaySession(null)).toBe(false);
  });

  it('now_a — 국장 정규(다음 종가 동시호가) · 미장 장 닫힘(다음 프리마켓)', () => {
    const d = parseMarketSession(raw('a')).data;
    const kr = sessionRow(d, 'KR');
    expect(kr).toMatchObject({ status: 'READY', state: 'REGULAR', day: 'TRADING_DAY', special: null });
    expect(kr?.next).toEqual({ state: 'CLOSE_AUCTION', at: '2026-09-23T06:20:00.000000Z' });
    expect(sessionRow(d, 'US')?.next).toEqual({ state: 'PRE_OPEN', at: '2026-09-23T08:00:00.000000Z' });
  });

  it('수능일 — 달력이 지정한 10:00 개장 · 16:30 종료와 바뀐 경계', () => {
    const kr = sessionRow(parseMarketSession(wrap(csat)).data, 'KR');
    expect(kr?.state).toBe('PRE_OPEN');
    expect(kr?.special?.note).toBe('달력 지정 특별 장시간(KST) — 정규장 개장 10:00(평소 09:00) · 정규장 종료 16:30(평소 15:30)');
    expect(kr?.special?.changes.find((c) => c.boundary === 'regular_open')).toEqual({ boundary: 'regular_open', standard: '09:00', stated: '10:00' });
  });

  it('상태 코드 · HH:MM · 필수 키가 계약 밖이면 거부', () => {
    const badState = raw('a');
    badState.data.markets[0].state = 'NXT';
    expect(contractPath(() => parseMarketSession(badState))).toBe('$.data.markets[0].state');
    const badMinute = wrap(csat);
    badMinute.data.markets[0].special.changes[0].stated = '9:00';
    expect(contractPath(() => parseMarketSession(badMinute))).toBe('$.data.markets[0].special.changes[0].stated');
    const noNext = raw('a');
    delete noNext.data.markets[1].next;
    expect(contractPath(() => parseMarketSession(noNext))).toBe('$.data.markets[1].next');
    const noReason = raw('a');
    delete noReason.data.markets[0].blank_reason;
    expect(contractPath(() => parseMarketSession(noReason))).toBe('$.data.markets[0].blank_reason');
  });
});

describe('세션 칩 풀이 — 서버 상태만, 시각은 KST', () => {
  it('now_a — 국장 정규 · 미장 마감, 다음 전환은 KST 로', () => {
    const v = sessionView(parseMarketSession(raw('a')).data, NOW_A);
    expect(v.kr).toBe('정규');
    expect(v.us).toBe('마감');
    expect(v.text).toBe('국장 정규장 · 다음 종가 동시호가 15:20 KST / 미장 장 닫힘 · 다음 프리마켓 17:00 KST — 거래소 달력 기준');
  });

  it('now_b — 거래일이 아닌 날의 CLOSED 는 "휴장" + 서버 사유, 다음 거래일 시각은 날짜까지', () => {
    const d = parseMarketSession(raw('b')).data;
    const v = sessionView(d, NOW_B);
    expect(v.kr).toBe('휴장');
    expect(v.us).toBe('마감');
    expect(v.text).toContain('국장 장 닫힘 · 거래소 휴장일 — 달력(');
    expect(v.text).toContain('다음 장전 시간외 09.28 08:00 KST');
  });

  it('장후 시간외(국장 17:30) · 프리마켓(미장 04:30 ET)', () => {
    const v = sessionView(parseMarketSession(wrap(afterMarket)).data, Date.parse('2026-09-23T08:30:00Z'));
    expect(v.kr).toBe('장후');
    expect(v.us).toBe('프리');
    expect(v.text).toContain('다음 장 닫힘 20:00 KST');
    expect(v.text).toContain('다음 정규장 22:30 KST');
  });

  it('수능일 풀이에 달력 지정 장시간 문장이 그대로 들어간다', () => {
    const v = sessionView(parseMarketSession(wrap(csat)).data, Date.parse('2025-11-13T00:30:00Z'));
    expect(v.kr).toBe('장전');
    expect(v.text).toContain('정규장 개장 10:00(평소 09:00)');
  });

  it('달력을 못 읽으면 "세션 판정 불가" + 서버 사유(닫힘으로 바꾸지 않음)', () => {
    const d = parseMarketSession(wrap(notReady)).data;
    const v = sessionView(d, NOW_A);
    expect(v.kr).toBeNull();
    expect(v.us).toBeNull();
    expect(v.text).toBe(`세션 판정 불가 — ${d.blank_reason}`);
    expect(sessionChipLabel(sessionRow(d, 'KR'))).toBeNull();
  });

  it('한 시장만 모르면 그 시장만 "판정 불가"', () => {
    const env = raw('a');
    Object.assign(env.data.markets[1], { status: 'NOT_READY', state: null, day: null, phases: [], next: null, blank_reason: '배포가 US 를 거래하지 않음' });
    const v = sessionView(parseMarketSession(env).data, NOW_A);
    expect(v.kr).toBe('정규');
    expect(v.us).toBe('판정 불가');
    expect(v.text).toContain('미장 세션 판정 불가 — 배포가 US 를 거래하지 않음');
  });
});
