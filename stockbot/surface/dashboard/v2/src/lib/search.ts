// 다중어 검색 — 공백으로 토큰을 쪼개고 **합집합(OR)** 으로 모은다.
// "해양 우주" → 해양이 들어간 것 ∪ 우주가 들어간 것. 대소문자 무시.
// 매칭 대상 = 종목명 · 심볼 · 섹터명(haystack 에 미리 합쳐 소문자로 캐시).

import type { MapLayout } from './layout';
import type { MapNode } from './types';

export interface SearchHit {
  index: number;
  sectorIndex: number;
}

export interface SearchResult {
  tokens: string[];
  /** null = 검색 비활성(전부 정상 표시) */
  matched: Set<number> | null;
  hits: SearchHit[];
  total: number;
}

export const EMPTY_SEARCH: SearchResult = { tokens: [], matched: null, hits: [], total: 0 };
const MAX_HITS = 50;

export function tokenize(query: string): string[] {
  return query
    .trim()
    .toLowerCase()
    .split(/\s+/)
    .filter((t) => t.length > 0);
}

export function runSearch(layout: MapLayout | null, nodes: MapNode[] | null, query: string): SearchResult {
  const tokens = tokenize(query);
  if (!layout || !nodes || tokens.length === 0) return EMPTY_SEARCH;
  const matched = new Set<number>();
  const hay = layout.haystack;
  for (let i = 0; i < hay.length; i++) {
    const h = hay[i];
    for (let t = 0; t < tokens.length; t++) {
      if (h.includes(tokens[t])) {
        matched.add(i);
        break;
      }
    }
  }
  // 목록은 시총 내림차순(= orderByMcap) 상위 MAX_HITS 만.
  const hits: SearchHit[] = [];
  const order = layout.orderByMcap;
  for (let k = 0; k < order.length && hits.length < MAX_HITS; k++) {
    const i = order[k];
    if (matched.has(i)) hits.push({ index: i, sectorIndex: layout.sectorOf[i] });
  }
  return { tokens, matched, hits, total: matched.size };
}

export interface HitGroup {
  sectorIndex: number;
  sectorName: string;
  items: SearchHit[];
}

export function groupHits(layout: MapLayout, hits: SearchHit[]): HitGroup[] {
  const by = new Map<number, HitGroup>();
  const order: number[] = [];
  for (const h of hits) {
    let g = by.get(h.sectorIndex);
    if (!g) {
      const s = layout.sectors[h.sectorIndex];
      g = { sectorIndex: h.sectorIndex, sectorName: s ? s.name : '미상', items: [] };
      by.set(h.sectorIndex, g);
      order.push(h.sectorIndex);
    }
    g.items.push(h);
  }
  return order.map((i) => by.get(i) as HitGroup);
}
