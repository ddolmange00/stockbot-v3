/**
 * `ui.market_direction.v1` 가드 — 손 견본(`fixtures/marketDirection.ts`)을 봉투에 싸 계약 가드에 통과시키고, 판정 · 근거 · 사유가 서버 값
 * 그대로 오는지(판정 없는 시장은 null + 사유 · 백분위 없는 근거는 null + 사유) 보고, 게이지 위치가 서버 점수만으로 정해지는지 본다.
 */
import { describe, expect, it } from 'vitest';
import { fixtureTopic } from '../fixtures/index';
import { ContractError } from './guard';
import { directionOf, evidenceValue, gauge, parseMarketDirection } from './marketDirection';

type Loose = Record<string, any>;
const raw = (): Loose => structuredClone(fixtureTopic('a', 'marketDirection')) as Loose;

describe('ui.market_direction.v1 가드', () => {
  it('판정 점수는 음수도 받는다(경계 쪽 합) — 정수 아니면 거절', () => {
    const r = raw();
    r.data.markets[0].score = -1;
    r.data.markets[1].score = -3;
    const d = parseMarketDirection(r).data;
    expect(directionOf(d, 'KR')!.score).toBe(-1);
    expect(directionOf(d, 'US')!.score).toBe(-3);
    const g = gauge(directionOf(d, 'US')!);
    expect(g === null || Number.isFinite(g.needle)).toBe(true);
    r.data.markets[0].score = -0.5;
    expect(() => parseMarketDirection(r)).toThrow(ContractError);
  });

  it('국장 · 미장 블록이 판정과 근거를 함께 싣는다', () => {
    const d = parseMarketDirection(raw()).data;
    const kr = directionOf(d, 'KR')!;
    expect(kr.verdict).toBe('NEUTRAL');
    expect(kr.verdict_word).toBe('중립');
    expect(kr.evidence.map((e) => e.key)).toEqual(['KR_VKOSPI', 'KR_PUT_CALL_5D', 'KR_TREND', 'KR_BREADTH_5D']);
    expect(directionOf(d, 'US')!.verdict).toBe('FAVORABLE');
    expect(d.rule).toBe('direction.2026-10-27.2');
  });

  it('백분위 없는 근거는 null + 사유 — 0 이 아니다', () => {
    const us = directionOf(parseMarketDirection(raw()).data, 'US')!;
    const y10 = us.evidence.find((e) => e.key === 'US_10Y_20D')!;
    expect(y10.percentile).toBeNull();
    expect(y10.percentile_blank_reason).toMatch(/고정 폭/);
    // 규칙 .2: VIX 는 VKOSPI 와 같은 백분위(1년 이력 — 10-27 KIS 이력 적재).
    const vix = us.evidence.find((e) => e.key === 'US_VIX')!;
    expect(vix.percentile).toBe(61.3);
    expect(vix.window_points).toBe(252);
    expect(vix.lean).toBe('NEUTRAL');
  });

  it('판정 없는 시장 = null + 사유(근거 3개 미만)', () => {
    const r = raw();
    const kr = r.data.markets[0];
    const why = { code: 'NOT_READY', text: '기울기를 읽은 근거 2/3 — 판정하지 않음', have: 2, need: 3, unit: '개' };
    for (const key of ['verdict', 'verdict_word', 'score', 'sentence']) {
      kr[key] = null;
      kr[`${key}_blank_reason`] = why;
    }
    const m = directionOf(parseMarketDirection(r).data, 'KR')!;
    expect(m.verdict).toBeNull();
    expect(m.verdict_blank_reason).toMatch(/근거 2\/3/);
    expect(gauge(m)).toBeNull();
  });

  it('알 수 없는 기울기 코드는 계약 위반', () => {
    const r = raw();
    r.data.markets[0].evidence[0].lean = 'BULLISH';
    expect(() => parseMarketDirection(r)).toThrow(ContractError);
  });

  it('게이지 = 서버 점수 ÷ 기울기를 읽은 근거 수, 띠 경계 = ±1.5 자리', () => {
    const d = parseMarketDirection(raw()).data;
    const kr = gauge(directionOf(d, 'KR')!)!;
    expect(kr.needle).toBe(90);
    expect(kr.rightEdge).toBeCloseTo(56.25);
    expect(kr.leftEdge).toBeCloseTo(123.75);
    const us = gauge(directionOf(d, 'US')!)!;
    expect(us.needle).toBe(45);
    expect(us.needle).toBeLessThan(us.rightEdge);
  });

  it('근거 값 글자 = 단위 변환만', () => {
    const d = parseMarketDirection(raw()).data;
    const by = (m: 'KR' | 'US', key: string) => directionOf(d, m)!.evidence.find((e) => e.key === key)!;
    expect(evidenceValue(by('KR', 'KR_TREND'))).toBe('상승');
    expect(evidenceValue(by('KR', 'KR_BREADTH_5D'))).toBe('44.0%');
    expect(evidenceValue(by('US', 'US_10Y_20D'))).toBe('+0.08%p');
    expect(evidenceValue(by('US', 'US_DOLLAR_20D'))).toBe('-1.42');
  });

  it('옵션 한 줄은 서버 문장 그대로', () => {
    const o = parseMarketDirection(raw()).data.options_read;
    expect(o.sentence).toMatch(/최근 9거래일 중 2번째로 높음/);
    expect(o.lean).toBe('CAUTION');
    // 순위 말 = 서버 문장의 그 말 그대로(파생 숫자 줄) — 싣지 않는 이전 서버면 null.
    expect(o.put_call_oi_rank_word).toBe('최근 9거래일 중 2번째로 높음');
    const old = raw();
    delete old.data.options_read.put_call_oi_rank_word;
    expect(parseMarketDirection(old).data.options_read.put_call_oi_rank_word).toBeNull();
  });
});
