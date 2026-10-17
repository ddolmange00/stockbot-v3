/**
 * 미진입 기록 접기(DESK-1018 §3.4) — 같은 후보가 같은 사유 묶음으로 연달아 미진입이면 한 줄 "×N"(처음·마지막 시각).
 * 순수 함수 — 행의 순서(서버 = 최근 먼저)와 값을 바꾸지 않고 이웃한 같은 행만 묶는다. 판정을 만들지 않는다.
 */
import type { NoTradeRow } from '../../data/runtime';

export interface NoTradeFold {
  /** 묶음의 맨 앞 행(서버 순서상 가장 최근). */
  row: NoTradeRow;
  /** 묶인 행 수(1 = 접지 않음). */
  count: number;
  /** 묶음에서 가장 이른 결정 시각(행 순서 끝), 시각 없는 행만이면 null. */
  first_at: string | null;
  /** 묶음에서 가장 늦은 결정 시각(행 순서 앞). */
  last_at: string | null;
}

/** 같은 묶음인가 — 후보 id 와 사유 목록(순서 포함)이 같고, 데이터 품질·빠진 조건도 같을 때. */
function same(a: NoTradeRow, b: NoTradeRow): boolean {
  return (
    a.candidate_id === b.candidate_id &&
    a.data_quality === b.data_quality &&
    a.missing_condition === b.missing_condition &&
    a.reasons.length === b.reasons.length &&
    a.reasons.every((r, i) => r === b.reasons[i])
  );
}

export function foldNoTrades(rows: readonly NoTradeRow[]): NoTradeFold[] {
  const out: NoTradeFold[] = [];
  for (const row of rows) {
    const last = out[out.length - 1];
    if (last && same(last.row, row)) {
      last.count += 1;
      if (row.decided_at !== null) last.first_at = row.decided_at;
      if (last.last_at === null) last.last_at = row.decided_at;
      continue;
    }
    out.push({ row, count: 1, first_at: row.decided_at, last_at: row.decided_at });
  }
  return out;
}
