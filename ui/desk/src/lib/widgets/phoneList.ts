/**
 * 폰 긴 목록의 묶음 · 앞 몇 줄(10-27 폰 문법, 정민님 "저런느낌좋아" — 한 구획 = 폰 한 화면, 긴 목록은 앞 몇 줄 + [더 보기]):
 * 목록을 정해진 순서의 묶음으로 나눠 묶음 머리(`PhoneHead level="group"`) 밑에 앞 몇 줄만 보이고, [더 보기]는 한 번에 `step` 줄씩 편다.
 * 항목 순서는 받은 그대로(서버 순서) — 화면은 나누기만 하고 새 순서 · 값을 만들지 않는다.
 */

export interface PhoneGroup<T, K extends string = string> {
  key: K;
  items: T[];
}

/** `order` 순서의 묶음(빈 묶음은 뺀다). 묶음 안 순서 = 입력 순서. `order` 에 없는 열쇠의 항목은 맨 뒤 묶음들로(처음 나온 순서). */
export function groupInOrder<T, K extends string>(items: readonly T[], keyOf: (item: T) => K, order: readonly K[]): PhoneGroup<T, K>[] {
  const by = new Map<K, T[]>();
  for (const it of items) {
    const k = keyOf(it);
    const list = by.get(k);
    if (list) list.push(it);
    else by.set(k, [it]);
  }
  const keys = [...order.filter((k) => by.has(k)), ...[...by.keys()].filter((k) => !order.includes(k))];
  return keys.map((key) => ({ key, items: by.get(key)! }));
}

/** 이어지는 같은 열쇠끼리 한 묶음(날짜 머리처럼 입력이 이미 그 순서일 때) — 순서 유지. */
export function groupRunsBy<T>(items: readonly T[], keyOf: (item: T) => string): PhoneGroup<T>[] {
  const out: PhoneGroup<T>[] = [];
  for (const it of items) {
    const k = keyOf(it);
    const last = out.at(-1);
    if (last && last.key === k) last.items.push(it);
    else out.push({ key: k, items: [it] });
  }
  return out;
}

/** 앞 몇 줄 뒤에 두 줄 이하만 남으면 [더 보기] 대신 다 보인다("1종목 남음" 단추 한 줄이 그 한 줄보다 길다). */
export const MORE_SLACK = 2;

/** 처음 보일 줄 수 — 남는 줄이 `MORE_SLACK` 이하면 전부. */
export function firstShown(total: number, first: number): number {
  return total <= first + MORE_SLACK ? total : first;
}

/**
 * [더 보기] 글자 — 다 펼쳤으면 접기, 남았으면 남은 수. 처음 줄 수로 다 보이면 null(단추 없음).
 * `unit` = 세는 말(종목 · 건 · 줄).
 */
export function moreLabel(total: number, shown: number, first: number, unit = '종목'): string | null {
  if (total <= first + MORE_SLACK) return null;
  if (shown >= total) return `앞 ${first}${unit}만 보기`;
  return `더 보기 · ${(total - shown).toLocaleString('ko-KR')}${unit} 남음`;
}

/** [더 보기]를 누른 뒤 보일 줄 수 — 다 펼쳤으면 앞 몇 줄로 접고, 아니면 `step` 줄 더(끝을 넘지 않음). */
export function nextShown(total: number, shown: number, first: number, step: number): number {
  return shown >= total ? first : Math.min(total, shown + step);
}
