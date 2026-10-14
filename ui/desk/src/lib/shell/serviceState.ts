/**
 * 감독기가 띄우지 않고 맡은 자식(실거래 집행 — 감독기 `adopted`, 2026-10-14)이 떠 있지 않은가. 실거래는 정민님이 켜기 전까지 꺼 둔 것이
 * 정상일 수 있어, 시스템 화면 · 안전 서랍이 이것을 '멈춤'(장애)이 아니라 회색 주의로 그리게 하는 판정 하나 · 말 한 줄.
 */
import type { ServiceRow } from '../data/runtime';
import { reasonTerm } from '../reasons.svelte';

/** 맡은 자식이 떠 있지 않다(감독기가 실행 아님이라고 적음). */
export function adoptedDown(s: Pick<ServiceRow, 'adopted' | 'supervisor'>): boolean {
  return s.adopted !== null && s.supervisor?.running === false;
}

/** 미가동 한 줄 — 원인 코드의 사전 말(코드가 없으면 제어 통로 상태). 툴팁 = 감독기 원문 결함 · 작업 이름. */
export function adoptedDownText(s: Pick<ServiceRow, 'adopted' | 'supervisor' | 'unavailable_code'>): { text: string; tip: string | null } {
  const why = s.unavailable_code
    ? reasonTerm({ code: s.unavailable_code }, ['ops']).text
    : s.adopted?.control_connected
      ? '제어 통로는 연결됨 — 실행 기록과 다름'
      : '제어 통로가 연결되지 않음';
  const tip = [s.supervisor?.fault ?? null, s.adopted ? `예약 작업 ${s.adopted.task}` : null].filter((x): x is string => !!x).join(' · ');
  return { text: `실거래 집행 미가동 · ${why}`, tip: tip || null };
}
