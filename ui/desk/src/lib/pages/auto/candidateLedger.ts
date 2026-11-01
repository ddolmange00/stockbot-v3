/**
 * 후보 장부 한 행의 칸(DESK-1101 §3-1 FR-1 · FR-2, plan/impl/DESK-1101-RUN.md P1-2) — 자동매매 › 후보 · 브리핑 러너 후보 · 종목 화면이
 * 같은 행(`ui.ai_selection.v1`)을 같은 함수로 그린다. 그래서 한 종목의 단계 · 진입가 · 현재가 · 거리 · 등급이 화면마다 다를 수 없다.
 * 값은 서버 행 그대로(서버가 앞세운 셋업의 숫자) — 화면은 글자로 옮기고 순서만 바꿀 뿐 단계 · 등급 · 문장을 만들지 않는다(AGENTS §3).
 */
import { LEDGER_PIPELINE, type AiCounts, type AiRow, type LedgerStage } from '../../data/aiSelection';
import { say } from '../../glossary';
import { decimalText } from './view';

/** 진입가까지 — 서버 bp(진입가 − 기준가, 기준가 대비) → `+1.56%` · `−1.56%`. */
export function distanceText(bp: number | null): string | null {
  if (bp === null) return null;
  const sign = bp > 0 ? '+' : bp < 0 ? '−' : '';
  return `${sign}${(Math.abs(bp) / 100).toFixed(2)}%`;
}

/** 브리핑 러너 후보가 묻는 단계 — 아직 진입할 수 있는 행(관찰 · 보유 · AI 관심 · 제외 · 관문 막힘은 서버가 뺀다). */
export const BRIEF_STAGES: readonly LedgerStage[] = ['CANDIDATE', 'AI_SELECTED', 'ENTRY_WAIT', 'SIGNAL', 'ORDER'];

/** 한 행이 세 화면에 적는 칸. */
export interface LedgerCells {
  /** 단계(용어집 말). */
  stage: string;
  /** 진입 신호 · 주문 — 강조. */
  hot: boolean;
  entry: string | null;
  current: string | null;
  /** 진입가까지(서버 bp → %). */
  distance: string | null;
  card: string | null;
  stock: string | null;
  /** AI 최종 등급(최종 후보는 순위와) — 판정이 없으면 null. */
  ai: string | null;
  /** 이유 한 줄(서버 문장). */
  reason: string;
}

export function ledgerCells(row: AiRow): LedgerCells {
  const ai = row.ai;
  return {
    stage: say('ledgerStage', row.stage),
    hot: row.stage === 'SIGNAL' || row.stage === 'ORDER',
    entry: row.entry === null ? null : decimalText(row.entry),
    current: row.current?.price ? decimalText(row.current.price) : null,
    distance: distanceText(row.entry_distance_bp),
    card: row.card_grade,
    stock: row.stock_grade === null ? null : row.stock_grade === 'UNGRADED' ? '등급 없음' : row.stock_grade,
    ai: ai === null ? null : ai.grade === 'FINAL' && ai.rank !== null ? `${say('aiGrade', ai.grade)} ${ai.rank}` : say('aiGrade', ai.grade),
    reason: row.reason_line,
  };
}

const far = (r: AiRow) => (r.entry_distance_bp === null ? Number.POSITIVE_INFINITY : Math.abs(r.entry_distance_bp));

/** 브리핑 — 서버가 단계로 거른 행을 진입가까지 거리 가까운 순(거리 없는 행은 뒤, 같으면 서버 순서). */
export function briefRows(rows: readonly AiRow[]): AiRow[] {
  return rows
    .map((row, i) => ({ row, i }))
    .sort((a, b) => far(a.row) - far(b.row) || a.i - b.i)
    .map((x) => x.row);
}

/** 브리핑 머리 — 서버가 센 단계별 수(0 인 단계는 빼고). */
export function briefMeta(counts: AiCounts): string {
  return BRIEF_STAGES.filter((s) => counts.stages[s] > 0)
    .map((s) => `${say('ledgerStage', s)} ${counts.stages[s].toLocaleString('ko-KR')}`)
    .join(' · ');
}

/** 종목 화면 — 물은 종목의 행(서버가 그 종목 행만 싣는다), 없으면 null. */
export function rowOf(rows: readonly AiRow[], symbol: string): AiRow | null {
  return rows.find((r) => r.symbol === symbol || r.instrument_id === symbol) ?? null;
}

/**
 * 단계 표시 줄의 자리 — 파이프라인 단계는 제 자리, 곁가지는 그 후보가 멈춘 자리(AI 관심 · 제외 = AI 선정 자리, 관문 막힘 = 진입 대기
 * 자리, 서버 `ledger.rs` 의 순위와 같다). 표시 기하일 뿐 단계는 서버 값.
 */
export function stageStep(stage: LedgerStage): { at: number; stopped: boolean } {
  switch (stage) {
    case 'AI_WATCH':
    case 'AI_REJECT':
      return { at: 2, stopped: true };
    case 'GATE_REFUSED':
      return { at: 3, stopped: true };
    default:
      return { at: (LEDGER_PIPELINE as readonly string[]).indexOf(stage), stopped: false };
  }
}
