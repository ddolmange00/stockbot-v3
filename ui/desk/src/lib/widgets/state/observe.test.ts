/**
 * 관측 표지의 코드 목록 — 판단 권한 0 이라고 서버가 밝힌 코드만 표지가 된다(러너 판단·스캔 입력 자격·계좌 접근·모르는 코드는 아님).
 */
import { describe, expect, it } from 'vitest';
import { say } from '../../glossary';
import { commonObserve, OBSERVE_CODES, observeOnly } from './observe';

describe('observeOnly', () => {
  it('판단 권한 0 코드는 표지', () => {
    for (const code of ['OBSERVE_ONLY', 'CONTEXT_ONLY', 'EXPLANATION_ONLY', 'WATCH_ONLY', 'DISPLAY_ONLY', 'RESEARCH_ONLY_NOT_EXECUTION',
      'RESEARCH_ONLY_THEORY_PRIOR_NOT_EXECUTION', 'OBSERVATION_WEIGHT_0', 'OBSERVATION_ONLY_NOT_SELECTION_OR_ENTRY']) {
      expect(observeOnly(code)).toBe(true);
    }
  });

  it('러너 판단·스캔 입력 자격·계좌 접근·모르는 코드·빈 값은 표지 없음', () => {
    for (const code of ['SHADOW_DECISION', 'PIT', 'READ_ONLY', 'REQUIRED', 'CONFIRMATORY', 'SOMETHING_NEW', '', null, undefined]) {
      expect(observeOnly(code)).toBe(false);
    }
  });

  it('목록의 코드는 모두 사전에 뜻이 있다(툴팁이 원 코드로 새지 않게)', () => {
    for (const code of OBSERVE_CODES) expect(say('authority', code, '')).not.toBe('');
  });
});

describe('commonObserve', () => {
  it('모든 행이 판단 권한 0 이면 첫 코드', () => {
    expect(commonObserve(['WATCH_ONLY', 'WATCH_ONLY'])).toBe('WATCH_ONLY');
  });

  it('하나라도 아니거나 행이 없으면 표지 없음', () => {
    expect(commonObserve(['WATCH_ONLY', null])).toBeNull();
    expect(commonObserve(['WATCH_ONLY', 'SHADOW_DECISION'])).toBeNull();
    expect(commonObserve([])).toBeNull();
  });
});
