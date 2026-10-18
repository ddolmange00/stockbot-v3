/**
 * 미국 리서치 구성의 빈칸 사유 — 약관으로 읽기를 멈춘 원천은 화면 문장에서 빼고 툴팁 근거로만 둔다(리드 10-18: 원천 없는 항목 =
 * 화면에서 제외, 개발 목록만). 멈춘 원천은 서버 구조 `stopped_sources[]`(T4.1-B, `rust/stock-analysis/src/company_us/research.rs`
 * `Stopped` — 원천 · 코드 · 문장)로 읽는다: 서버 사유 문장은 그 원천마다 `<코드>: <문장>` 부분을 그대로 담으므로, 화면 몫 = 사유
 * 문장에서 그 부분을 뺀 나머지. 화면이 코드 목록을 따로 들거나 판정하지 않는다.
 */

/** 서버 `stopped_sources[]` 한 항목. */
export interface StoppedSource {
  source: string;
  code: string;
  text: string;
}

export interface ResearchReason {
  /** 화면에 보일 부분(없으면 null). */
  shown: string | null;
  /** 툴팁에만 둘 부분 — 멈춘 원천의 서버 문장(코드 없이). */
  stopped: string[];
}

/** 서버 `stopped_sources` → 항목 목록(키가 없으면 빈 목록, 모양이 다른 항목은 읽지 않는다). */
export function stoppedSources(value: unknown): StoppedSource[] {
  if (!Array.isArray(value)) return [];
  return value.flatMap((v) => {
    const o = v as Record<string, unknown> | null;
    return o && typeof o.source === 'string' && typeof o.code === 'string' && typeof o.text === 'string' ? [{ source: o.source, code: o.code, text: o.text }] : [];
  });
}

/** 서버 사유 문장과 멈춘 원천 → 화면 몫과 툴팁 몫. */
export function researchReason(reason: string | null | undefined, stopped: readonly StoppedSource[]): ResearchReason {
  let rest = typeof reason === 'string' ? reason : '';
  for (const s of stopped) rest = rest.split(`${s.code}: ${s.text}`).join('');
  // 뺀 자리의 이음표(`; `)만 정리한다.
  rest = rest.replace(/(\s*;\s*)+/g, '; ').replace(/^\s*;\s*|\s*;\s*$/g, '').trim();
  return { shown: rest === '' ? null : rest, stopped: stopped.map((s) => s.text) };
}

/** 화면에서 뺄 구성인가 — 기록이 없고 사유가 약관으로 멈춘 원천뿐(그 원천만 해당하는 산업). */
export function onlyStopped(reason: ResearchReason, records: unknown): boolean {
  return reason.shown === null && reason.stopped.length > 0 && !(Array.isArray(records) && records.length > 0);
}
