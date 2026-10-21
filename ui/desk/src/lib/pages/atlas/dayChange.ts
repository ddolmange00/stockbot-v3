/**
 * 종목 등락(FIX-1021 B6 (a)) — 서버 값 두 갈래를 한 목록 안에서 섞지 않고 하나만 고른다:
 * - 장중 스윕이 LIVE 면 `ui.atlas_intraday.v1` stocks[].change_bp(오늘 등락, 스윕 표본 종목만).
 * - 아니면 `ui.market_map.v1` rows close_change_bp(레이크 일봉의 마지막 두 완료 종가, 날짜 = close_date).
 * 어느 갈래인지·기준 시각/날짜·서버 규칙 문장을 함께 돌려준다. 값은 서버 것 그대로(bp), 화면은 정렬·표기만.
 */
import type { AtlasIntradayData } from '../../data/atlasIntraday';
import type { MarketMapData } from '../../data/atlas';

export interface DayChanges {
  /** LIVE = 장중 스윕(오늘) · CLOSE = 지난 완료 세션 종가. */
  basis: 'LIVE' | 'CLOSE';
  /** 종목 코드 → 등락(bp). 값이 없는 종목은 싣지 않는다. */
  bp: ReadonlyMap<string, number>;
  /** CLOSE 일 때 종목 코드 → 마지막 종가 날짜. */
  date: ReadonlyMap<string, string>;
  /** 장중 스윕 시각(LIVE) — RFC3339. */
  asOf: string | null;
  /** 서버 규칙 문장(`day_change.rule`). */
  rule: string;
}

export function dayChanges(map: MarketMapData, intraday: AtlasIntradayData | null): DayChanges {
  if (intraday !== null && intraday.status === 'LIVE') {
    const bp = new Map<string, number>();
    for (const s of intraday.stocks) if (s.change_bp !== null) bp.set(s.code, s.change_bp);
    return { basis: 'LIVE', bp, date: new Map(), asOf: intraday.as_of, rule: map.day_change.rule };
  }
  const bp = new Map<string, number>();
  const date = new Map<string, string>();
  for (const n of map.nodes) {
    if (n.close_change_bp === null) continue;
    bp.set(n.code, n.close_change_bp);
    if (n.close_date !== null) date.set(n.code, n.close_date);
  }
  return { basis: 'CLOSE', bp, date, asOf: null, rule: map.day_change.rule };
}

/** bp → "+1.23%" · "−0.40%" · "0.00%". */
export function bpPct(bp: number): string {
  const v = bp / 100;
  return `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(2)}%`;
}

export interface Mover {
  code: string;
  name: string;
  bp: number;
  date: string | null;
}

export interface SectorMovers {
  up: Mover[];
  down: Mover[];
  /** 구성 종목 수 · 그중 등락 값이 있는 수. */
  members: number;
  known: number;
  /** CLOSE 일 때 실린 종가 날짜들(새 날짜 먼저) — 날짜가 여럿이면 화면이 그렇다고 적는다. */
  dates: string[];
}

/** 지도 섹터 번호 `sector` 의 구성 종목 중 등락 상·하위 `n`(값 순서일 뿐 점수 아님). */
export function sectorMovers(map: MarketMapData, sector: number, ch: DayChanges, n = 5): SectorMovers {
  const members = map.nodes.filter((x) => x.sector === sector);
  const rows: Mover[] = [];
  for (const m of members) {
    const bp = ch.bp.get(m.code);
    if (bp === undefined) continue;
    rows.push({ code: m.code, name: m.name, bp, date: ch.date.get(m.code) ?? null });
  }
  const byDesc = [...rows].sort((a, b) => b.bp - a.bp || a.code.localeCompare(b.code));
  const up = byDesc.filter((r) => r.bp > 0).slice(0, n);
  const down = [...rows].sort((a, b) => a.bp - b.bp || a.code.localeCompare(b.code)).filter((r) => r.bp < 0).slice(0, n);
  const dates = [...new Set(rows.map((r) => r.date).filter((d): d is string => d !== null))].sort().reverse();
  return { up, down, members: members.length, known: rows.length, dates };
}
