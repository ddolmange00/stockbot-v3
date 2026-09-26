/**
 * 시장 후보(§17) 화면 부품의 순수 함수 — 가상 스크롤 창 계산 · 면 필터 거르기 · 레이더 좌표 · 표시 글자.
 * 값을 만들지 않는다: 거르기는 서버 행을 빼기만 하고(순서 그대로), 레이더 좌표는 서버 점수를 그대로 반지름으로 쓴다.
 */
import type { DiscoverMarket, Facet, RunnerJoin, ScanRow } from '../../data/discover';

// ─────────────────────────────── 가상 스크롤 ───────────────────────────────

export interface VirtualWindow {
  /** 그릴 첫 행(포함). */
  start: number;
  /** 그릴 마지막 행 다음(제외). */
  end: number;
  /** 첫 그릴 행의 위쪽 오프셋(px). */
  offset: number;
  /** 전체 높이(px). */
  total: number;
}

/**
 * 고정 행 높이 가상 스크롤 — 보이는 행 + 위아래 `overscan` 행만 그린다(218행 → DOM ≈ 30행, §13 단계 4 "16ms 이내").
 * 스크롤 위치가 범위를 벗어나도(탄성 스크롤·행 수 감소) 창은 목록 안에 머문다.
 */
export function virtualWindow(scrollTop: number, viewport: number, rowHeight: number, count: number, overscan: number): VirtualWindow {
  const total = Math.max(0, count) * rowHeight;
  if (count <= 0 || rowHeight <= 0) return { start: 0, end: 0, offset: 0, total };
  const top = Math.min(Math.max(0, scrollTop), Math.max(0, total - Math.max(0, viewport)));
  const first = Math.floor(top / rowHeight);
  const visible = Math.ceil(Math.max(0, viewport) / rowHeight) + 1;
  const start = Math.max(0, first - overscan);
  const end = Math.min(count, first + visible + overscan);
  return { start, end, offset: start * rowHeight, total };
}

/** 행 `index` 가 보이도록 하는 scrollTop(이미 보이면 그대로). */
export function scrollToRow(scrollTop: number, viewport: number, rowHeight: number, index: number): number {
  const top = index * rowHeight;
  const bottom = top + rowHeight;
  if (top < scrollTop) return top;
  if (bottom > scrollTop + viewport) return bottom - viewport;
  return scrollTop;
}

// ─────────────────────────────── 면 필터 ───────────────────────────────

export const FACET_KEYS = ['grade', 'entry_strategy', 'candidate_type', 'axis_hit', 'sector_flag', 'origin'] as const;
export type FacetKey = (typeof FACET_KEYS)[number];

/** 면 필터 선택 — 칸마다 고른 코드(null = 값 없음). 빈 칸은 거르지 않는다. */
export type FacetSelection = Partial<Record<FacetKey, readonly (string | null)[]>>;

/** 행이 그 면에서 가진 값(서버 `facets` 가 센 것과 같은 필드). */
export function facetValues(row: ScanRow, key: FacetKey, market: DiscoverMarket): (string | null)[] {
  switch (key) {
    case 'grade':
      return [row.grade?.grade ?? null];
    case 'entry_strategy':
      return [market === 'KR' ? row.entry_strategy : row.playbook];
    case 'candidate_type':
      return row.candidate_types.length ? row.candidate_types : [null];
    case 'axis_hit':
      return row.grade?.axes_hit.length ? row.grade.axes_hit : [null];
    case 'sector_flag':
      return [row.sector_rs_flag];
    case 'origin':
      return [row.candidate_origin];
  }
}

/** 거르기(순서 그대로) — 고른 칸마다 행 값 중 하나라도 선택에 있어야 남는다. */
export function filterRows(rows: readonly ScanRow[], selection: FacetSelection, market: DiscoverMarket): ScanRow[] {
  const active = FACET_KEYS.filter((k) => (selection[k]?.length ?? 0) > 0);
  if (active.length === 0) return [...rows];
  return rows.filter((row) => active.every((k) => facetValues(row, k, market).some((v) => selection[k]!.includes(v))));
}

/** 선택 토글(같은 코드를 다시 누르면 뺀다). */
export function toggleFacet(selection: FacetSelection, key: FacetKey, code: string | null): FacetSelection {
  const current = selection[key] ?? [];
  const next = current.includes(code) ? current.filter((c) => c !== code) : [...current, code];
  return { ...selection, [key]: next };
}

export function selectionCount(selection: FacetSelection): number {
  return FACET_KEYS.reduce((n, k) => n + (selection[k]?.length ?? 0), 0);
}

/** 면 칸의 코드가 서버 `facets` 에 있는지(시장이 바뀌어 사라진 선택을 걷어 낼 때). */
export function pruneSelection(selection: FacetSelection, facets: Record<FacetKey, Facet[]> | null): FacetSelection {
  if (!facets) return {};
  const out: FacetSelection = {};
  for (const k of FACET_KEYS) {
    const known = new Set(facets[k].map((f) => f.code));
    const kept = (selection[k] ?? []).filter((c) => known.has(c));
    if (kept.length) out[k] = kept;
  }
  return out;
}

// ─────────────────────────────── 레이더 ───────────────────────────────

export interface RadarPoint {
  key: string;
  row: ScanRow;
  /** 0–1 좌표(중심 0.5, 0.5). */
  x: number;
  y: number;
  /** 구역 이름(각도 기준 — 국장 = 섹터 선도·부진 표지, 미장 = 섹터). */
  zone: string;
}

export interface RadarZone {
  name: string;
  /** 구역 가운데 각도(rad, 12시 = 0, 시계 방향). */
  angle: number;
  count: number;
}

/**
 * 레이더 — 각도 = 섹터 구역(국장은 섹터 이름이 없어 생산자 `sector_rs_flag` 세 구역), 반지름 = 맥락 점수(서버 값 0–100 을
 * 그대로 — 높을수록 중심 밖). 점수가 없는 행은 그리지 않고 수만 센다(0 으로 두지 않는다). 구역 안 각도는 표 순서대로 고르게 편다.
 */
export function radar(rows: readonly ScanRow[], market: DiscoverMarket): { points: RadarPoint[]; zones: RadarZone[]; unscored: number } {
  const zoneOf = (row: ScanRow) => (market === 'KR' ? (row.sector_rs_flag ?? '표시 없음') : (row.sector ?? '섹터 없음'));
  const scored = rows.filter((r) => r.scores.context !== null);
  const names = [...new Set(scored.map(zoneOf))];
  const span = (2 * Math.PI) / Math.max(1, names.length);
  const zones: RadarZone[] = names.map((name, i) => ({ name, angle: i * span + span / 2, count: scored.filter((r) => zoneOf(r) === name).length }));
  const seen = new Map<string, number>();
  const points = scored.map((row, idx) => {
    const zone = zoneOf(row);
    const zi = names.indexOf(zone);
    const count = zones[zi].count;
    const k = seen.get(zone) ?? 0;
    seen.set(zone, k + 1);
    const angle = zi * span + ((k + 0.5) / count) * span * 0.86 + span * 0.07;
    const r = 0.46 * Math.min(1, Math.max(0, (row.scores.context ?? 0) / 100));
    return { key: `${row.symbol ?? 'row'}-${idx}`, row, x: 0.5 + r * Math.sin(angle), y: 0.5 - r * Math.cos(angle), zone };
  });
  return { points, zones, unscored: rows.length - scored.length };
}

// ─────────────────────────────── 표시 ───────────────────────────────

const nf0 = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 0 });
const nf1 = new Intl.NumberFormat('ko-KR', { minimumFractionDigits: 1, maximumFractionDigits: 1 });
const nf2 = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 2 });

/** 점수(0–100) 한 자리. null = "—"(호출자가 사유를 옆에 둔다). */
export function scoreText(value: number | null): string {
  return value === null ? '—' : nf1.format(value);
}

/** 가격 — 국장은 원 단위 정수, 미장은 소수 둘째 자리까지. */
export function priceText(value: number | null, market: DiscoverMarket): string {
  if (value === null) return '—';
  return market === 'KR' ? nf0.format(value) : nf2.format(value);
}

export function countText(value: number | null): string {
  return value === null ? '—' : nf0.format(value);
}

/** 백분율(생산자 비율 0–1 → "88.3%"). */
export function ratioText(value: number | null): string {
  return value === null ? '—' : `${nf1.format(value * 100)}%`;
}

/** 러너 사실 한 줄의 글자 재료(상태 코드 · 진입 상태 · 대기 이유 · 마지막 미진입 사유) — 번역은 화면의 Term 이 한다. */
export function primaryRunner(runner: readonly RunnerJoin[] | null): RunnerJoin | null {
  if (!runner || runner.length === 0) return null;
  // 서버 순서 그대로의 첫 후보(여럿이면 화면이 "외 n" 을 붙인다).
  return runner[0];
}

/** 행 키(비교 선택·가상 스크롤 키) — 시장·종목·표시 순위. */
export function rowKey(row: ScanRow): string {
  return `${row.market}:${row.symbol ?? ''}:${row.display_rank ?? row.rank ?? ''}`;
}

/** 비교 담기 — 최대 3, 같은 키는 빼기. 넘치면 그대로(화면이 "최대 3" 을 알린다). */
export const COMPARE_MAX = 3;

export function toggleCompare(keys: readonly string[], key: string): string[] {
  if (keys.includes(key)) return keys.filter((k) => k !== key);
  if (keys.length >= COMPARE_MAX) return [...keys];
  return [...keys, key];
}
