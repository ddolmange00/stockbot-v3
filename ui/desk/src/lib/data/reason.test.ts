/** SB-52 사유 형식 — 문자열은 그대로, {code, text, …} 객체는 응답 입구에서 문장으로(가드는 그대로 문자열을 읽는다). */
import { describe, expect, it } from 'vitest';
import { ContractError, parseEnvelope, strOrNull, obj, opt } from './guard';
import { normalizeReasons, reasonSentence } from './reason';

describe('사유 객체 → 문장', () => {
  it('text 가 있으면 그 문장, 없으면 코드별 칸으로', () => {
    expect(reasonSentence({ code: 'STALE', text: '지수 원천이 10분 늦음', as_of: 'x' }, '$')).toBe('지수 원천이 10분 늦음');
    expect(reasonSentence({ code: 'ERROR', source: 'kis', message: 'EGW00201', at: '2026-10-13T00:00:00Z' }, '$')).toBe('오류 — kis — EGW00201 — 2026-10-13T00:00:00Z');
    expect(reasonSentence({ code: 'STALE', as_of: '2026-10-13T00:00:00Z' }, '$')).toBe('지연 — 마지막 값 2026-10-13T00:00:00Z');
    expect(reasonSentence({ code: 'NOT_READY', have: 180, need: 252, unit: '봉' }, '$')).toBe('준비 중 — 180/252봉');
    expect(reasonSentence({ code: 'UNJUDGEABLE', input: 'OHLCV.M5', quality: 'DEGRADED' }, '$')).toBe('판정 불가 — OHLCV.M5 DEGRADED');
    expect(reasonSentence({ code: 'NOT_APPLICABLE' }, '$')).toBe('해당 없음');
    expect(() => reasonSentence({ text: '코드 없음' }, '$')).toThrow(ContractError);
  });

  it('트리 전체의 사유 키만 바꾼다 — 문자열·null·다른 키는 그대로', () => {
    const raw = { blank_reason: { code: 'NOT_READY', have: 1, need: 3 }, rows: [{ mark_blank_reason: 'x', v: { code: 'KEEP' } }], other: null };
    expect(normalizeReasons(raw)).toEqual({ blank_reason: '준비 중 — 1/3', rows: [{ mark_blank_reason: 'x', v: { code: 'KEEP' } }], other: null });
    expect(() => normalizeReasons({ blank_reason: ['x'] })).toThrow(ContractError);
  });

  it('사유 사전 — ref 는 가장 가까운 사전 항목의 문장으로, 사전은 사본에서 빠진다', () => {
    const gone = { code: 'NOT_APPLICABLE', text: '한 번만 말할 사유' };
    const raw = {
      data: { reason_dict: { r1: gone }, a: null, a_blank_reason: { ref: 'r1' }, rows: [{ b: null, b_blank_reason: { ref: 'r1' } }], c_blank_reason: { code: 'STALE', as_of: 'x' } },
      v: { ref: 'r1' },
    };
    expect(normalizeReasons(raw)).toEqual({
      data: { a: null, a_blank_reason: '한 번만 말할 사유', rows: [{ b: null, b_blank_reason: '한 번만 말할 사유' }], c_blank_reason: '지연 — 마지막 값 x' },
      v: { ref: 'r1' },
    });
    // 사전에 없는 ref · 사전 밖의 ref · 다른 ref 를 가리키는 항목 · 객체가 아닌 사전 = 계약 위반
    expect(() => normalizeReasons({ reason_dict: { r1: gone }, a_blank_reason: { ref: 'r9' } })).toThrow(ContractError);
    expect(() => normalizeReasons({ data: { reason_dict: { r1: gone } }, a_blank_reason: { ref: 'r1' } })).toThrow(ContractError);
    expect(() => normalizeReasons({ reason_dict: { r1: { ref: 'r1' } }, a_blank_reason: { ref: 'r1' } })).toThrow(ContractError);
    expect(() => normalizeReasons({ reason_dict: ['x'] })).toThrow(ContractError);
  });

  it('응답 입구에서 바뀌어 기존 문자열 가드가 그대로 읽는다', () => {
    const env = parseEnvelope(
      { schema: 'ui.test.v1', snapshot_id: '0123456789abcdef', generated_at: '2026-10-13T00:00:00Z', source: { kind: 'x', files: [{ name: 'f', path: 'p', mtime: null, status: 'MISSING', blank_reason: { code: 'ERROR', message: '파일 없음' } }] }, data: { blank_reason: { code: 'STALE', text: '지연 — 원천 10분' } } },
      'ui.test.v1',
      (v, p) => strOrNull(opt(obj(v, p), 'blank_reason'), `${p}.blank_reason`),
    );
    expect(env.data).toBe('지연 — 원천 10분');
    expect(env.source.files[0].blank_reason).toBe('오류 — 파일 없음');
  });
});
