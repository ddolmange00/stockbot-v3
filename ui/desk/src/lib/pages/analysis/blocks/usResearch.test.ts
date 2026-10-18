import { describe, expect, it } from 'vitest';
import { onlyStopped, splitResearchReason } from './usResearch';

const TERMS =
  'USASPENDING_TERMS_STOPPED: 연방 Award(USAspending)는 약관 불명(B7 — D&B 데이터 체계적 수집 금지 조항)으로 읽지 않음 — 저장된 행은 보존하되 표시하지 않음';

describe('미국 리서치 사유 — 약관으로 멈춘 원천은 툴팁에만', () => {
  it('섞인 사유 = 나머지(ClinicalTrials · openFDA)만 화면에', () => {
    const r = splitResearchReason(`openFDA 최근 읽기 2026-10-01 — 14일 넘음; ${TERMS}`);
    expect(r.shown).toBe('openFDA 최근 읽기 2026-10-01 — 14일 넘음');
    expect(r.stopped).toEqual([TERMS]);
    expect(onlyStopped(r, [])).toBe(false);
  });

  it('멈춘 원천뿐이고 기록이 없으면 그 구성은 화면에서 뺀다', () => {
    const r = splitResearchReason(TERMS);
    expect(r.shown).toBeNull();
    expect(onlyStopped(r, [])).toBe(true);
    expect(onlyStopped(r, [{ id: 'x' }])).toBe(false);
  });

  it('사유 없음 · 다른 사유는 그대로', () => {
    expect(splitResearchReason(null)).toEqual({ shown: null, stopped: [] });
    expect(splitResearchReason('정규화 회사명이 정확히 일치하는 공식 행이 없습니다.').shown).toBe(
      '정규화 회사명이 정확히 일치하는 공식 행이 없습니다.',
    );
  });
});
