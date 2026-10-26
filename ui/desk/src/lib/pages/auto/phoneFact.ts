/**
 * 폰 시트의 이름–값 한 줄(`widgets/FactList` 의 `Fact`)을 만든다 — 값이 있으면 값(+ 툴팁), 없으면 서버 사유의 머리말만 값 자리에
 * (`머리 — 설명` 의 머리, 문장 전체는 툴팁). 원천 · 저장소 · 파일 이름이 섞인 긴 사유 문장을 시트에 펼치지 않는다(정민님 10-26 폰 문법 —
 * 개발 글자 금지). 값 · 사유는 서버 그대로 — 화면은 문장을 첫 ' — ' 에서 나눌 뿐이다.
 */
import { headClause } from '../../blank';
import type { Fact } from '../../widgets/FactList.svelte';

export function fact(
  label: string,
  value: string | null | undefined,
  why: string | null | undefined = null,
  hint: string | null | undefined = null,
  tone: 'up' | 'down' | null = null,
): Fact {
  if (value !== null && value !== undefined && value !== '') return { label, value, hint: hint ?? null, tone };
  const h = headClause(why ?? null);
  return { label, value: null, why: h.head || null, hint: h.tip ?? hint ?? null };
}
