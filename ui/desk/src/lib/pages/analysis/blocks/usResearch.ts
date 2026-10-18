/**
 * 미국 리서치 구성의 빈칸 사유 나누기 — 약관으로 멈춘 원천(`TERMS_STOPPED_CODES`)의 부분은 화면 문장에서 빼고 툴팁 근거로만 둔다
 * (리드 10-18: 원천 없는 항목 = 화면에서 제외, 개발 목록만). 서버가 `<코드>: <문장>` 부분을 `; ` 로 잇는 규칙
 * (`rust/stock-analysis/src/company_us/sector_official.rs` `TERMS_NOTE`)을 그대로 따른다 — 판정 없음.
 */

/** 약관으로 읽기를 멈춘 원천의 사유 코드(서버 `sector_official::TERMS_STOPPED`). */
export const TERMS_STOPPED_CODES: readonly string[] = ['USASPENDING_TERMS_STOPPED'];

export interface ResearchReason {
  /** 화면에 보일 부분(없으면 null). */
  shown: string | null;
  /** 툴팁에만 둘 부분(약관으로 멈춘 원천). */
  stopped: string[];
}

/** 서버 사유 문장 하나를 화면 몫과 툴팁 몫으로 나눈다. */
export function splitResearchReason(reason: string | null | undefined): ResearchReason {
  if (typeof reason !== 'string' || reason.trim() === '') return { shown: null, stopped: [] };
  const shown: string[] = [];
  const stopped: string[] = [];
  for (const part of reason.split('; ')) {
    if (TERMS_STOPPED_CODES.some((code) => part.startsWith(`${code}:`))) stopped.push(part);
    else if (part.trim() !== '') shown.push(part);
  }
  return { shown: shown.length ? shown.join('; ') : null, stopped };
}

/** 화면에서 뺄 구성인가 — 기록이 없고 사유가 약관으로 멈춘 원천뿐(그 원천만 해당하는 산업). */
export function onlyStopped(reason: ResearchReason, records: unknown): boolean {
  return reason.shown === null && reason.stopped.length > 0 && !(Array.isArray(records) && records.length > 0);
}
