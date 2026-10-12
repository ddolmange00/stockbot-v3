/**
 * 계약 공백 목록(정민님 2026-10-13 04:1x — "모르는 값은 … 원천이 없는 항목은 명시하지 말고"): 백엔드가 아직 그 값을 만들지 않는
 * 칸(생산자 없음 · 계약 이전 서버)은 메인 화면에 그리지 않고 여기 모은다. 화면이 `ContractGap` 을 그리려는 순간 등록되므로,
 * 백엔드가 값을 내기 시작하면 그 화면은 값을 그리고 더는 등록하지 않는다(자동으로 나타남). 목록은 이 세션에서 연 화면 기준이다.
 */
import { router } from '../router.svelte';

export interface GapEntry {
  field: string;
  reason: string;
  /** 처음 등록된 화면 주소. */
  where: string;
  seen_at: number;
}

class Gaps {
  entries = $state<Map<string, GapEntry>>(new Map());

  register(field: string, reason: string): void {
    const r = router.route;
    const where = `${r.kind === 'page' ? `${r.page}/${r.tab}` : r.path}${router.drawer ? ` · 서랍 ${router.drawer}` : ''}`;
    const key = `${where}|${field}|${reason}`;
    if (this.entries.has(key)) return;
    const next = new Map(this.entries);
    next.set(key, { field, reason, where, seen_at: Date.now() });
    this.entries = next;
  }

  get list(): GapEntry[] {
    return [...this.entries.values()].sort((a, b) => a.where.localeCompare(b.where) || a.field.localeCompare(b.field));
  }
}

export const contractGaps = new Gaps();
