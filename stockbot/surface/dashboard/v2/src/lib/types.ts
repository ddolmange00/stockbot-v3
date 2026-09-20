// 서버 계약 `market_map.v1` 미러 — stockbot/surface/dashboard/market_map_reader.py 와 동일 필드.
// 값이 없는 축은 null + quality "MISSING" 그대로 들어온다. 0 이나 "기타" 로 강등하지 않는다.

export type Quality = 'HEALTHY' | 'MISSING';
export type AnalysisMarket = 'KR' | 'US';

export interface MapSector {
  id: string;
  market: AnalysisMarket;
  code: string;
  name: string;
  count: number;
  mcap_100m: number | null;
  mcap_known: number;
}

export interface MapNode {
  id: string;
  symbol: string;
  name: string;
  market: string;
  analysis_market: AnalysisMarket;
  sector_id: string;
  sector_quality: Quality;
  mcap_100m: number | null;
  mcap_quality: Quality;
}

export interface MarketMapAsof {
  kr_sector: string | null;
  kr_value: string | null;
  us_universe: string | null;
}

export interface MarketMapCounts {
  nodes: number;
  kr: number;
  us: number;
  sectors: number;
  mcap_known: number;
}

export interface MarketMap {
  schema_version: string;
  asof: MarketMapAsof;
  counts: MarketMapCounts;
  sectors: MapSector[];
  nodes: MapNode[];
  blank_reasons: string[];
}

/** /api/desk/surface 에서 뽑아낸 심볼 집합. 실패는 숨기지 않고 status 로 드러낸다. */
export interface BadgeSets {
  candidates: Set<string>;
  watchlist: Set<string>;
  positions: Set<string>;
}

export type BadgeState =
  | { status: 'loading' }
  | { status: 'ok'; sets: BadgeSets }
  | { status: 'error'; reason: string };
