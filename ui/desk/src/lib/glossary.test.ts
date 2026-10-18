/**
 * 코드 → 화면 말 사전 — 아는 코드는 한국어, 모르는 코드는 원문 그대로(숨기지 않는다), `KIND:detail` 은 앞부분만 옮긴다.
 */
import { describe, expect, it } from 'vitest';
import { codeText, codeTip, REPORT_KEY_LABELS, say, term } from './glossary';

describe('term · say', () => {
  it('아는 코드 = 한국어 + 원 코드 보존', () => {
    expect(term('lane', 'ENTERED')).toEqual({ text: '진입', code: 'ENTERED', known: true });
    expect(say('strategy', 'SWING_BREAKOUT')).toBe('스윙 돌파');
    expect(say('basis', 'LATEST_COMPLETED_KR_SESSION')).toBe('직전에 끝난 국장 세션');
  });

  it('모르는 코드 = 원문 그대로(known false) — 툴팁이 용어집에 아직 없는 코드라고 말한다', () => {
    const t = term('strategy', 'NEW_PLAYBOOK');
    expect(t).toEqual({ text: 'NEW_PLAYBOOK', code: 'NEW_PLAYBOOK', known: false });
    expect(codeTip(t)).toBe('용어집에 아직 없는 코드 — 생산자 원문 NEW_PLAYBOOK');
    expect(codeTip(term('lane', 'READY'))).toBe('원 코드 READY');
  });

  it('KIND:detail — 경보 꼬리(구획 이름)는 구획 사전으로, 모르는 꼬리는 원문', () => {
    expect(say('alert', 'SECTION_BROKEN:instrument_workspaces')).toBe('구획 손상 · 종목 작업공간');
    expect(say('alert', 'FALLBACK_IN_USE:watchlist')).toBe('대체 원천 사용 중 · 관심종목');
    expect(say('alert', 'SECTION_BROKEN:new_section')).toBe('구획 손상 · new_section');
    expect(codeTip(term('alert', 'FALLBACK_IN_USE:watchlist'))).toBe('원 코드 FALLBACK_IN_USE:watchlist');
  });

  it('러너 전략 id = 패키지 이름 — 새 패키지(S12 · S13 · S14)도 이름으로, 원 코드 보존', () => {
    for (const [code, word] of [
      ['S12_STRUCTURE_PULLBACK', '구조 눌림(S12)'],
      ['S13_EARLY_UPTREND', '상승 초입(S13)'],
      ['S14_ADVERSE_ABSORB', '악재 소화 반등(S14)'],
      ['S06_SWING_TREND_FOLLOW', '스윙 추세 추종(S06)'],
    ] as const) {
      expect(term('strategy', code)).toEqual({ text: word, code, known: true });
    }
    // 원래의 전략 사전이 먼저.
    expect(say('strategy', 'S04_SWING_BREAKOUT')).toBe('S04 스윙 돌파');
  });

  it('null·빈 값 = 호출자의 공백 글자', () => {
    expect(term('status', null)).toBeNull();
    expect(say('status', '', '상태 미상')).toBe('상태 미상');
    expect(say('status', undefined)).toBe('—');
  });
});

describe('tag — 태그 edge 표의 러너 후보 태그', () => {
  it('셋업 태그는 이름과 진입 타이밍으로, 판정 표지는 그대로', () => {
    expect(say('tag', 'SETUP_A1_52W_HIGH_T2')).toBe('셋업 발화 · 52주 신고가 근접 돌파(장중 진입선 돌파)');
    expect(say('tag', 'SETUP_C6_SURGE_PULLBACK_T4_SHAPED')).toBe('셋업 진입권 · 급등 뒤 눌림(진입선 지정가)');
    expect(say('tag', 'SCAN_SETUP_SCANNED')).toBe('검색식 셋업 판정됨');
    // 규칙 scan-setups.2026-10-11.3 이 C5 H2 를 관찰 전용에서 뺐다 — 진입권 태그가 있다. 33번째 셋업(D3)도.
    expect(say('tag', 'SETUP_C5_H2_PULLBACK_T5_SHAPED')).toBe('셋업 진입권 · 일봉 H2 눌림(신호봉 고가 매수 스톱)');
    expect(say('tag', 'SETUP_D3_DOWNTREND_SUPPORT_LADDER_T4')).toBe('셋업 발화 · 하락추세 지지선 분할 매수(진입선 지정가)');
    expect(say('tag', 'D3_FILTER_HIT')).toBe('하락추세 지지선 거름 해당');
  });

  it('러너 후보 서랍의 말 — 태그 가족 · 태그 상태 · 검색식 답과 관문(13 검색식의 관문 전부)', () => {
    expect(say('tagFamily', 'scan_setup_shaped')).toBe('셋업 진입권');
    expect(say('tagStatus', 'SESSION_PASSED')).toBe('다음 세션이 먼저 와 기록 안 함');
    expect(say('screenerVerdict', 'DIED_AT')).toBe('탈락');
    // stock_data::screen::screeners 의 관문 이름 전부(검색식 13).
    for (const gate of [
      'TREND_UPTREND', 'SUPPORT_CONFLUENCE', 'VOLUME_DRYUP_PULLBACK', 'FUND_QUALITY_STRONG', 'REVERSAL_CONFIRMED', 'RS_LEADER',
      'TREND_TEMPLATE_PASS', 'BASE_BREAKOUT', 'VOLUME_SUPPORT', 'OVERHEAD_NOT_HEAVY', 'UPSIDE_ROOM', 'UPSIDE_ROOM_NEAR_OK',
      'TREND_TEMPLATE_PASS_OR_NEAR', 'PULLBACK_TIER', 'LEADER_RS_OR_THEME', 'SUPPLY_STREAK', 'RS_LEADER_OR_SUPPLY_ACCEL',
      'SHORT_COVER_FUEL', 'PRICE_IGNITION', 'SUE_PREMIUM', 'DRIFT_DIRECTION', 'MOMENTUM_52W_BREAKOUT', 'SECTOR_LEADING',
      'THEME_CLUSTER_MEMBER', 'THEME_LEADER_CANDIDATE', 'TURNOVER_FLOOR', 'NOT_LIMIT_UP_NEAR', 'VOLUME_MONEY_SURGE', 'CLOSE_STRONG',
      'LIMIT_UP_PROXIMITY', 'MCAP_CAP',
    ]) {
      expect(term('gate', gate)?.known, gate).toBe(true);
    }
  });

  it('레지스트리의 다른 태그는 이미 있는 사전에서 찾는다(앞 사전이 이김)', () => {
    expect(say('tag', 'SHORT_SURGE_PROXY')).toBe('공매도 급증 추정(대차·공매도 체결)');
    expect(say('tag', 'SCREENER_SEPA_STAGE2')).toBe('SEPA 2단계');
    expect(say('tag', 'F02_BREAKOUT_CONTINUATION')).toBe('돌파 지속');
    expect(say('tag', 'LEADERSHIP')).toBe('주도주');
    expect(say('tag', 'STOCK_TREND_UPTREND')).toBe('상승 추세');
    expect(say('tag', 'MPL_T3_DETECTED')).toBe('급등 뒤 3차 눌림');
    expect(term('tag', 'NOT_A_TAG')).toEqual({ text: 'NOT_A_TAG', code: 'NOT_A_TAG', known: false });
    // 다른 사전은 이어 찾지 않는다.
    expect(term('family', 'SCREENER_SEPA_STAGE2')?.known).toBe(false);
  });
});

describe('codeText — 뜻 모를 자리의 값 코드', () => {
  it('대문자·밑줄 식별자만 사전에서 찾고(앞 사전이 이김), 글·모르는 코드는 null', () => {
    expect(codeText('WATCHING')).toBe('관찰');
    expect(codeText('PENDING')).toBe('대기 중');
    expect(codeText('KOSPI')).toBeNull();
    expect(codeText('stale')).toBeNull();
    expect(codeText('원문 문장')).toBeNull();
  });

  it('세션 리포트 키 이름표는 사전의 reportKey 와 같은 객체', () => {
    expect(REPORT_KEY_LABELS.market_context).toBe('시장 맥락');
    expect(REPORT_KEY_LABELS.is_leading).toBe('선도');
  });
});
