/**
 * ui.market_context.v1 가드(DAT-22) — Rust 생산자 골든 `market_context_now_a.json`(lake 에 커밋한 행을 서버 모델로 읽은 출력)을
 * §14 봉투에 싸서 가드에 통과시킨다. 검사: 값 kind 별 열 · 서버 나이 판정 · 시계열 순서와 표시 통계 · 모르는 kind 거부.
 */
import { describe, expect, it } from 'vitest';
import { fixtureTopic } from '../fixtures/index';
import { ContractError } from './contracts';
import { fearGreedOf, fearGreedPart, krBreadth, krPreopen, lakeIndexOf, numberOf, parseMarketContext, usBreadth } from './market_context';

type Loose = Record<string, any>;
const raw = (): Loose => structuredClone(fixtureTopic('a', 'marketContext')) as Loose;

describe('ui.market_context.v1', () => {
  const env = parseMarketContext(raw());
  const kr = env.data.markets.KR;
  const us = env.data.markets.US;

  it('정수 kind 는 value_raw·scale, float kind 는 value — 표시 수는 서버 값 그대로 옮긴다', () => {
    expect(kr.latest.kr_breadth_kospi_adv.value_kind).toBe('QTY');
    expect(numberOf(kr.latest.kr_breadth_kospi_adv)).toBe(311);
    expect(kr.latest.kr_breadth_kospi_adv_ratio.value).toBeCloseTo(311 / 859);
    expect(kr.latest.kr_breadth_kospi_adv_ratio.sample_n).toBe(859);
    expect(numberOf(kr.latest.kr_mkt_vkospi)).toBe(42.42);
  });

  it('나이 판정은 서버 것 — 장전 예상은 개장(09:00) 뒤 낡음, 시장 폭은 5분 전이라 살아 있음', () => {
    expect(kr.latest.kr_preopen_kospi_exp_change_pct.stale).toBe(true);
    expect(kr.latest.kr_breadth_kospi_adv.stale).toBe(false);
    // 창에 묶인 장전 예상 · 거래일 판정 · 선택 일별 지표는 건강 판정에 세지 않는다 — 나머지가 다 살아 있으면 LIVE.
    expect(kr.state.health).toBe('LIVE');
    expect(kr.state.as_of_basis).toBe('LAKE_AVAILABLE_AT');
    expect(us.state.health).toBe('LIVE');
  });

  it('국장 실시간 공포·탐욕 — 지표 5개 평균 · 장 안이라 마감 판정 없음 · 일별 시계열은 따로', () => {
    const fg = kr.latest.kr_mkt_fear_greed_kospi;
    expect(fg.value).toBeCloseTo(38.38);
    expect(fg.sample_n).toBe(5);
    expect(fg.stale).toBe(false);
    expect(fg.market_closed).toBe(false);
    expect(kr.latest.kr_mkt_fear_greed_kospi_volatility.value).toBeCloseTo(12.9);
    expect(kr.series.kr_mkt_fear_greed_kospi_daily.points.map(([, v]) => v)).toEqual([41.2, 39.5, 40.1]);
    expect(numberOf(kr.latest.kr_mkt_open_day)).toBe(1);
  });

  it('게이지 값 = 실시간과 일별 종가 중 더 늦은 순간 · 일별 지표는 같은 거래일 행만', () => {
    const live = fearGreedOf(env.data, 'KR');
    expect(live?.basis).toBe('live');
    expect(live?.value.value).toBeCloseTo(38.38);
    expect(fearGreedPart(env.data, 'KR', live!, 'volatility')?.value).toBeCloseTo(12.9);

    // 실시간 수집이 아직 없으면 마지막 거래일 종가(09-22) — 그날 지표 4개, 전날 폭 점수는 붙이지 않는다.
    const noLive = raw();
    for (const key of Object.keys(noLive.data.markets.KR.latest)) {
      if (key === 'kr_mkt_fear_greed_kospi' || /^kr_mkt_fear_greed_kospi_(momentum|strength|breadth|volatility|safe_haven)$/.test(key)) {
        delete noLive.data.markets.KR.latest[key];
      }
    }
    const data = parseMarketContext(noLive).data;
    const daily = fearGreedOf(data, 'KR');
    expect(daily?.basis).toBe('daily');
    expect(daily?.value.value).toBeCloseTo(40.1);
    expect(fearGreedPart(data, 'KR', daily!, 'strength')?.value).toBeCloseTo(58.4);
    expect(fearGreedPart(data, 'KR', daily!, 'breadth')).toBeNull();

    // 장중(11:57)에 멈춘 실시간 값은 같은 거래일(09-23) 종가가 들어오면 진다 — 비교는 개장 라벨이 아니라 그날 마감 순간.
    const sameDay = raw();
    sameDay.data.markets.KR.latest.kr_mkt_fear_greed_kospi_daily.ts = '2026-09-23T00:00:00.000000Z';
    expect(fearGreedOf(parseMarketContext(sameDay).data, 'KR')?.basis).toBe('daily');
  });

  it('시장판 VKOSPI 칸 = 실시간과 거래일 종가 중 더 늦은 값 + 같은 순간의 KIS 전일 대비율', () => {
    const live = lakeIndexOf(env.data, 'vkospi');
    expect(live?.basis).toBe('live');
    expect(live?.value.value).toBeCloseTo(42.98);
    expect(live?.change?.value).toBeCloseTo(1.32);

    // 실시간이 없으면 마지막 거래일 종가(09-22)와 그날의 대비율.
    const noLive = raw();
    delete noLive.data.markets.KR.latest.kr_mkt_vkospi_last;
    delete noLive.data.markets.KR.latest.kr_mkt_vkospi_last_change_pct;
    const daily = lakeIndexOf(parseMarketContext(noLive).data, 'vkospi');
    expect(daily?.basis).toBe('daily');
    expect(daily?.value.value).toBeCloseTo(42.42);
    expect(daily?.change?.value).toBeCloseTo(-1.33);

    // 다른 순간의 대비율은 붙이지 않는다.
    const skew = raw();
    skew.data.markets.KR.latest.kr_mkt_vkospi_last_change_pct.ts = '2026-09-23T02:52:00.000000Z';
    expect(lakeIndexOf(parseMarketContext(skew).data, 'vkospi')?.change).toBeNull();
  });

  it('시장 폭 = 서버 종목 수 그대로 · 장전 예상은 서버가 낡았다고 보기 전까지만', () => {
    const b = krBreadth(env.data, 'kospi');
    expect([b?.adv, b?.unch, b?.dec, b?.limitUp, b?.limitDown]).toEqual([311, 55, 548, 0, 0]);
    expect(b?.ratio?.value).toBeCloseTo(311 / 859);
    expect(krPreopen(env.data, 'kospi')).toBeNull(); // 08:45 KST 예상은 정오에 낡음
    const fresh = raw();
    fresh.data.markets.KR.latest.kr_preopen_kospi_exp_change_pct.stale = false;
    const pre = krPreopen(parseMarketContext(fresh).data, 'kospi');
    expect(pre?.change.value).toBe(2);
    expect(pre?.adv).toBe(507);
  });

  it('미장 시장 폭(us_breadth_*) = 서버 종목 수 그대로 · 머리 행과 같은 세션 행만 · 행이 없으면 null', () => {
    // 골든에는 미장 폭 행이 없다 — 없으면 칸도 없다(null).
    expect(usBreadth(env.data)).toBeNull();
    // us_breadth 생산자 행 꼴(QTY, ts = 그 세션 정규장 개장, 미장 age 36시간 규칙)을 끼운다. 신저가는 전 세션 행 — 붙이지 않는다.
    const qty = (n: number, ts: string) => ({
      value_kind: 'QTY',
      value: null,
      value_raw: n,
      value_scale: 0,
      sample_n: 1,
      ts,
      available_at: '2026-09-22T11:20:00.000000Z',
      quality: 'HEALTHY',
      stale: false,
      market_closed: false,
      stale_rule: 'age',
      stale_after_minutes: 2160,
    });
    const s = '2026-09-21T13:30:00.000000Z';
    const withUs = raw();
    Object.assign(withUs.data.markets.US.latest, {
      us_breadth_advances: qty(1830, s),
      us_breadth_declines: qty(1102, s),
      us_breadth_unchanged: qty(41, s),
      us_breadth_member_count: qty(2973, s),
      us_breadth_new_high_count: qty(88, s),
      us_breadth_new_low_count: qty(19, '2026-09-18T13:30:00.000000Z'),
    });
    const b = usBreadth(parseMarketContext(withUs).data);
    expect([b?.adv, b?.unch, b?.dec, b?.members, b?.newHigh, b?.newLow]).toEqual([1830, 41, 1102, 2973, 88, null]);
    expect(b?.head.ts).toBe(s);
  });

  it('시계열 = 오래된 것부터, 표시 통계(직전 대비·백분위)는 서버 계산', () => {
    const vk = kr.series.kr_mkt_vkospi;
    expect(vk.points.map(([, v]) => v)).toEqual([43.56, 42.99, 42.42]);
    expect(vk.change).toBeCloseTo(-0.57);
    expect(vk.percentile).toBeCloseTo(33.3);
    // 미장 CNN 공포·탐욕(2026-10-18 수집 중단 — 약관 부록 C5): 남은 행은 latest·시계열에 없고 latest_omitted 로만 센다.
    expect(Object.keys(us.series)).toEqual([]);
    expect(Object.keys(us.latest).some((key) => key.startsWith('us_mkt_fear_greed_cnn'))).toBe(false);
    expect(us.latest_omitted.map((o) => [o.prefix, o.count])).toEqual([['us_mkt_fear_greed_cnn', 8]]);
  });

  it('나이 판정 규칙 이름은 서버가 준다 — 세션 규칙은 분이 없다(null)', () => {
    expect(kr.latest.kr_mkt_fear_greed_kospi.stale_rule).toBe('kr_session');
    expect(kr.latest.kr_mkt_fear_greed_kospi.stale_after_minutes).toBeNull();
    expect(kr.latest.kr_mkt_vkospi.stale_rule).toBe('kr_daily');
    expect(kr.latest.kr_preopen_kospi_exp_change_pct.stale_rule).toBe('kr_preopen');
    expect(us.latest.us_idx_vix_ovrs_nmix_prpr.stale_rule).toBe('age');
    expect(us.latest.us_idx_vix_ovrs_nmix_prpr.stale_after_minutes).toBe(2160);
  });

  it('주간 발표 규칙(us_weekly — Fed H.10 · EIA)도 받는다 — 미장 거시 행 하나가 봉투 전체(국장 공탐지수 포함)를 떨구지 않게', () => {
    const weekly = raw();
    weekly.data.markets.US.latest.us_idx_vix_ovrs_nmix_prpr.stale_rule = 'us_weekly';
    const parsed = parseMarketContext(weekly);
    expect(parsed.data.markets.US.latest.us_idx_vix_ovrs_nmix_prpr.stale_rule).toBe('us_weekly');
    expect(fearGreedOf(parsed.data, 'KR')).not.toBeNull();
  });

  it('모르는 value_kind · 비-boolean stale · 빠진 market_closed 는 계약 오류(0·기본값으로 채우지 않음)', () => {
    const badKind = raw();
    badKind.data.markets.KR.latest.kr_mkt_vkospi.value_kind = 'PERCENT';
    expect(() => parseMarketContext(badKind)).toThrow(ContractError);
    const badStale = raw();
    badStale.data.markets.US.latest.us_idx_vix_ovrs_nmix_prpr.stale = 'no';
    expect(() => parseMarketContext(badStale)).toThrow(ContractError);
    const noClosed = raw();
    delete noClosed.data.markets.KR.latest.kr_mkt_fear_greed_kospi.market_closed;
    expect(() => parseMarketContext(noClosed)).toThrow(ContractError);
  });
});
