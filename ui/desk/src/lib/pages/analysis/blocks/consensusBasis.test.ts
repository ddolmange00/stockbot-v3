import { describe, expect, it } from 'vitest';
import { basisOpinionTag, basisSummaryNote } from './consensusBasis';

describe('컨센서스 블록 — 가격 기준 판정(O-26, 서버 값 그대로)', () => {
  it('뺀 수와 확인 못 한 수를 적고, 0 · 없음이면 말하지 않는다', () => {
    expect(basisSummaryNote({ target_basis_moved_count: 1, target_basis_unchecked_count: 2 })).toBe(
      '가격 기준 바뀐 목표가 1곳 제외(분할 · 증자 전 의견) · 기준가 확인 못 한 목표가 2곳(평균에 포함)',
    );
    expect(basisSummaryNote({ target_basis_moved_count: 3 })).toBe('가격 기준 바뀐 목표가 3곳 제외(분할 · 증자 전 의견)');
    expect(basisSummaryNote({ target_basis_moved_count: 0, target_basis_unchecked_count: 0 })).toBeNull();
    expect(basisSummaryNote({})).toBeNull();
    expect(basisSummaryNote(null)).toBeNull();
    // 정수가 아닌 값 · 음수는 서버 계약 밖 — 지어내지 않는다.
    expect(basisSummaryNote({ target_basis_moved_count: -1, target_basis_unchecked_count: 1.5 })).toBeNull();
  });

  it('의견 행은 서버가 기준가 비를 실었을 때만 표지', () => {
    const t = basisOpinionTag({ firm: 'KB', basis_moved_ratio: 0.4007 });
    expect(t?.text).toBe('기준 바뀜');
    expect(t?.tip).toContain('0.40배');
    expect(basisOpinionTag({ firm: 'KB' })).toBeNull();
    expect(basisOpinionTag({ basis_moved_ratio: Number.NaN })).toBeNull();
    expect(basisOpinionTag({ basis_moved_ratio: null })).toBeNull();
  });
});
