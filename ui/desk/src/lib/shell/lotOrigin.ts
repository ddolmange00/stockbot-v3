/**
 * 로트를 연 쪽(§9-3, de a9dfc7d9d · 리드 10-15) — 러너 관리 기록의 표시 그대로: 사람의 신규 진입으로 연 로트는 HUMAN(열 때 정해지고
 * 바뀌지 않음), 표시가 없으면 AUTO. 표시가 생기기 전에 열린 로트는 모두 시스템이 열었으므로 AUTO 는 사실이지만, 찍힌 값과 헷갈리지
 * 않게 툴팁에 그 근거를 적는다. 그 뒤 사람이 손댔는지는 개입 표시(intervention)가 말한다 — 이것과 다른 축.
 */
export const LOT_ORIGIN_WORD: Record<string, string> = { HUMAN: '사람 로트', AUTO: '자동 로트' };

export function lotOriginTip(origin: string | null): string | null {
  if (origin === 'HUMAN') return '사람이 연 로트 — 러너 기록에 사람의 신규 진입으로 열었다는 표시가 있다(로트를 열 때 정해지고 바뀌지 않음). 그 뒤 사람이 손댔는지는 개입 표시';
  if (origin === 'AUTO')
    return '시스템이 연 로트 — 러너 기록에 사람이 열었다는 표시가 없다. 사람이 연 로트만 표시가 남고, 표시가 생기기(2026-10-15) 전에 열린 로트는 모두 시스템이 열었다 — 찍힌 값이 아니라 표시가 없다는 기록. 그 뒤 사람이 손댔는지는 개입 표시';
  return null;
}
