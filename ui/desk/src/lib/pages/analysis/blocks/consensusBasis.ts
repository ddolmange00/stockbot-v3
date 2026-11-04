/**
 * O-26 남은 것 ②(INSTALL-20261104b #11): 분석 페이지 컨센서스 블록이 서버의 가격 기준 판정을 그대로 적는다 — 기준이 바뀐
 * (분할 · 무상 · 유상증자 전) 목표가를 요약에서 뺀 수(`target_basis_moved_count`), 기준을 확인 못 한 목표가 수
 * (`target_basis_unchecked_count`, 요약에 남음), 의견 행의 `basis_moved_ratio`. 새 판정 · 재계산 없음 — 값이 없으면 아무 말도 하지 않는다.
 * 종목 상세의 같은 문장은 `stock/detail/detailModel.ts` `targetView`.
 */
type Row = Record<string, unknown>;

const count = (v: unknown): number | null => (typeof v === 'number' && Number.isInteger(v) && v >= 0 ? v : null);

/** 요약 아래 한 줄 — 뺀 수 · 확인 못 한 수(있을 때만). 둘 다 없거나 0 이면 null. */
export function basisSummaryNote(c: Row | null): string | null {
  if (!c) return null;
  const moved = count(c.target_basis_moved_count);
  const unchecked = count(c.target_basis_unchecked_count);
  const parts = [
    moved !== null && moved > 0 ? `가격 기준 바뀐 목표가 ${moved}곳 제외(분할 · 증자 전 의견)` : null,
    unchecked !== null && unchecked > 0 ? `기준가 확인 못 한 목표가 ${unchecked}곳(평균에 포함)` : null,
  ].filter((p): p is string => p !== null);
  return parts.length ? parts.join(' · ') : null;
}

/** 의견 행 표지 — 서버가 그 의견의 기준가 비(진술 종가 ÷ 분석 일봉 종가)를 실었을 때만. */
export function basisOpinionTag(o: Row): { text: string; tip: string } | null {
  const r = o.basis_moved_ratio;
  if (typeof r !== 'number' || !Number.isFinite(r) || r <= 0) return null;
  return {
    text: '기준 바뀜',
    tip: `이 의견의 기준 종가가 지금 일봉 기준의 ${r.toFixed(2)}배 — 분할 · 증자 전 가격 기준이라 목표가 평균에서 뺐음(서버 판정)`,
  };
}
