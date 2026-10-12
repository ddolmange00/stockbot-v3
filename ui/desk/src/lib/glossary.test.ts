/**
 * 코드 → 화면 말 사전 — 아는 코드는 한국어, 모르는 코드는 원문 그대로(숨기지 않는다), `KIND:detail` 은 앞부분만 옮긴다.
 */
import { describe, expect, it } from 'vitest';
import { codeText, codeTip, REPORT_KEY_LABELS, say, term } from './glossary';

describe('term · say', () => {
  it('아는 코드 = 한국어 + 원 코드 보존', () => {
    expect(term('lane', 'ENTERED')).toEqual({ text: '진입', code: 'ENTERED', known: true });
    expect(say('strategy', 'BREAKOUT_WAIT')).toBe('돌파 대기');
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
    expect(say('alert', 'FALLBACK_IN_USE:kr_earnings')).toBe('대체 원천 사용 중 · 국장 실적 일정');
    expect(say('alert', 'SECTION_BROKEN:new_section')).toBe('구획 손상 · new_section');
    expect(codeTip(term('alert', 'FALLBACK_IN_USE:kr_earnings'))).toBe('원 코드 FALLBACK_IN_USE:kr_earnings');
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
    // 관찰 전용 셋업에는 진입권 태그가 없다 — 사전에도 없다(원문 그대로).
    expect(term('tag', 'SETUP_C5_H2_PULLBACK_T5_SHAPED')?.known).toBe(false);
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
