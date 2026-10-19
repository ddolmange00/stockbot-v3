/**
 * 한 절의 리포트 배치 표를 그릴 몫으로 나눈다 — 절 값(`ui.company_report_data.v1`, G15 '지금 값')과 리포트 줄(`ui.company_report.v1`)이
 * 같은 규칙을 쓴다(D1 가). 라이브 구획이 이미 그리는 표(`liveTables`)는 뺀다.
 * - 빌더가 만든 표 → 그림(밸류에이션은 배수의 기준 표가 맨 앞 — `orderTables`).
 * - 만들지 못한 표 → 원인 줄(같은 원인은 한 줄로 묶음).
 * - 응답에서 빠진 표(형식 결함으로 가드가 뺀 것) → 결함 줄.
 * - 없는 입력 → '○ {입력} 없음 · {원인}'(표 원인 줄 · 그린 표의 빈칸이 이미 말한 원인, 라이브 구획만 읽는 입력은 다시 쓰지 않음).
 * 화면이 값을 만들지 않는다 — 고르고 묶기만.
 */
import { orderTables, type ReportInput, type ReportTableData } from '../../../data/companyReport';
import { layoutTable } from '../../../data/companyReportLayout';
import { causeView, type CauseView } from '../../../glossary-report';

export interface TableParts {
  drawn: ReportTableData[];
  gaps: { titles: string[]; cause: CauseView; code: string }[];
  /** 응답에 없던 표의 제목(배치 제목, 배치에도 없으면 id). */
  lost: string[];
  missingInputs: ReportInput[];
}

export const NO_PARTS: TableParts = { drawn: [], gaps: [], lost: [], missingInputs: [] };

/** `ids` = 이 절의 표 id(어느 순서든) · `tables` = 받은 표 · `inputs` = 이 절의 표가 읽는 입력 상태. */
export function tableParts(
  sectionId: string,
  ids: readonly string[],
  tables: ReadonlyMap<string, ReportTableData>,
  inputs: readonly ReportInput[],
  liveTables: readonly string[],
): TableParts {
  const drawn: ReportTableData[] = [];
  const gaps = new Map<string, { titles: string[]; cause: CauseView; code: string }>();
  const lost: string[] = [];
  for (const id of orderTables(sectionId, ids)) {
    if (liveTables.includes(id)) continue;
    const t = tables.get(id);
    if (!t) {
      lost.push(layoutTable(id)?.title ?? id);
      continue;
    }
    if (t.blank) {
      const key = `${t.blank.code}\u0000${t.blank.detail}`;
      const g = gaps.get(key) ?? { titles: [], cause: causeView(t.blank), code: t.blank.code };
      g.titles.push(t.title);
      gaps.set(key, g);
      continue;
    }
    drawn.push(t);
  }
  // 이미 말한 원인(표 원인 줄 · 그린 표의 빈칸)은 입력 줄로 다시 쓰지 않고, 라이브 구획만 읽는 입력은 그 구획이 말한다(한 사실 한 곳).
  const said = new Set([...gaps.values()].map((g) => g.code));
  for (const t of drawn) for (const r of t.rows) for (const c of r.cells) if (c.blank) said.add(c.blank.code);
  const reads = new Set(
    ids.filter((id) => !liveTables.includes(id)).flatMap((id) => tables.get(id)?.inputs ?? layoutTable(id)?.inputs ?? []),
  );
  const missingInputs = inputs.filter((i) => i.status !== 'OK' && reads.has(i.id) && !(i.cause && said.has(i.cause.code)));
  return { drawn, gaps: [...gaps.values()], lost, missingInputs };
}

/** 그릴 것이 하나도 없는가. */
export function partsEmpty(p: TableParts): boolean {
  return p.drawn.length === 0 && p.gaps.length === 0 && p.lost.length === 0 && p.missingInputs.length === 0;
}
