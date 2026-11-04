/**
 * O-30c: 폴이 8-K 본문에서 읽은 주당 현금 대가(현금 합병 1.01 · 현금 상폐 3.01)의 화면 문장 — 서버 `kernel.cash_per_share` ·
 * `cash_merger` 그대로, 값이 없으면 null(지어내지 않음). 분석 페이지 공시 목록과 종목 상세 소식 목록이 같은 문장을 쓴다.
 */
export function disclosureCashText(kernel: { cash_per_share?: string | null; cash_merger?: boolean } | null | undefined): string | null {
  const cash = kernel?.cash_per_share;
  if (!cash) return null;
  return kernel?.cash_merger ? `현금 합병 계약 $${cash} — 진행 중이면 진입 제외` : `주당 현금 $${cash}`;
}
