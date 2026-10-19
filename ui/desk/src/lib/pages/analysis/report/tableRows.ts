/**
 * 리포트 표의 행 나누기(정민님 10-19 "값 없는 칸이 줄마다 같은 말") — 값이 하나라도 있는 행은 그리고, 값이 하나도 없는 행은 원인 코드별로
 * 한 줄('값 없음 n항목 · 원인')로 묶는다. 항목 이름 · 생산자 설명은 그 줄의 툴팁. 화면이 값을 만들지 않는다 — 나누고 묶기만.
 * - 격자(MATRIX)는 축을 지키려고 행을 빼지 않는다 — 전부 비었을 때만 묶음 줄.
 * - 표 넓이(`wide`)는 배치 그리드에서 두 칸을 다 쓸지 — 열이 많은 표 · 긴 원문 인용 표.
 */
import type { Cause, ReportTableData, ReportTableRow } from '../../../data/companyReport';
import type { Render } from '../../../data/companyReportLayout';

export interface EmptyGroup {
  /** 묶은 원인(행의 첫 빈칸 원인 — 그 코드로 묶는다). */
  cause: Cause;
  /** 묶인 행 이름(표 순서). */
  labels: string[];
  /** 툴팁 줄 — '행 이름 — 생산자 설명'. */
  details: string[];
}

export interface RowSplit {
  rows: ReportTableRow[];
  empty: EmptyGroup[];
}

const valued = (r: ReportTableRow): boolean => r.cells.some((c) => c.evidence_id !== null);

/** 행을 그릴 것 · 묶음 줄로 나눈다. 칸이 하나도 없는 행은 값 없는 행이다(원인 = 표의 원인, 없으면 행 이름). */
export function splitRows(table: Pick<ReportTableData, 'rows' | 'blank'>, render: Render): RowSplit {
  const anyValued = table.rows.some(valued);
  if (render === 'MATRIX' && anyValued) return { rows: table.rows, empty: [] };
  const rows: ReportTableRow[] = [];
  const groups = new Map<string, EmptyGroup>();
  for (const r of table.rows) {
    if (valued(r)) {
      rows.push(r);
      continue;
    }
    const first = r.cells.find((c) => c.blank !== null)?.blank ?? table.blank ?? { code: 'CELL_ABSENT', detail: `${r.label} — 칸 없음` };
    const g = groups.get(first.code) ?? { cause: first, labels: [], details: [] };
    g.labels.push(r.label);
    g.details.push(first.detail ? `${r.label} — ${first.detail}` : r.label);
    groups.set(first.code, g);
  }
  return { rows, empty: [...groups.values()] };
}

/**
 * 두 칸 배치에서 처음부터 한 줄을 다 쓰는 표 — 원문 인용 목록 · 열 6개 이상 목록 · 열 8개 이상 표. 그 밖은 반 칸에 두고, 그린 뒤 실제 폭이
 * 칸보다 넓으면 한 줄로 넓힌다(SectionTables `measure`).
 */
export function wideTable(table: Pick<ReportTableData, 'id' | 'columns'>, render: Render): boolean {
  if (table.id === 'relations' || table.id === 'risk_factors' || table.id === 'risk_disclosures') return true;
  if (render === 'LIST') return table.columns.length > 5;
  return table.columns.length > 7;
}
