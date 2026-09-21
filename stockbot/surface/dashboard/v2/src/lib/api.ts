import type { BadgeSets, MarketMap } from './types';

/**
 * 개발 편의 스위치: `pnpm dev` + `?fixture=1` 일 때만 로컬 픽스처를 읽는다.
 * fetch 경로라서 번들에는 절대 포함되지 않는다(정적 import 금지).
 */
function useFixture(): boolean {
  if (!import.meta.env.DEV) return false;
  try {
    return new URLSearchParams(window.location.search).has('fixture');
  } catch {
    return false;
  }
}

export const MAP_URL = '/api/v2/map';
export const FIXTURE_URL = '/fixtures/market_map.sample.json';
export const SURFACE_URL = '/api/desk/surface?sections=candidates,watchlist,positions';

export interface MapSource {
  map: MarketMap;
  source: 'api' | 'fixture';
}

export async function fetchMarketMap(): Promise<MapSource> {
  const fixture = useFixture();
  const url = fixture ? FIXTURE_URL : MAP_URL;
  const res = await fetch(url, { headers: { accept: 'application/json' } });
  if (!res.ok) {
    throw new Error(`${url} → HTTP ${res.status} ${res.statusText}`);
  }
  const body = (await res.json()) as MarketMap;
  if (!body || body.schema_version !== 'market_map.v1') {
    throw new Error(`schema_version 불일치: ${String(body && body.schema_version)} (기대 market_map.v1)`);
  }
  if (!Array.isArray(body.nodes) || !Array.isArray(body.sectors)) {
    throw new Error('nodes/sectors 배열이 아니다');
  }
  return { map: body, source: fixture ? 'fixture' : 'api' };
}

function collectSymbols(rows: unknown): Set<string> {
  const out = new Set<string>();
  if (!Array.isArray(rows)) return out;
  for (const row of rows) {
    if (row && typeof row === 'object') {
      const sym = (row as Record<string, unknown>).symbol;
      if (typeof sym === 'string' && sym.trim()) out.add(sym.trim().toUpperCase());
    }
  }
  return out;
}

/** 배지(후보/워치/보유) 전용 최소 조회. 실패하면 던진다 — 조용한 폴백 없음. */
export async function fetchBadgeSets(): Promise<BadgeSets> {
  const res = await fetch(SURFACE_URL, { headers: { accept: 'application/json' } });
  if (!res.ok) throw new Error(`HTTP ${res.status} ${res.statusText}`);
  const body = (await res.json()) as Record<string, unknown>;
  // 서버는 "요청했지만 생산자에 없는 섹션" 을 sections_included 로 구분해 준다 — 빠진 섹션을
  // 빈 배지("등록 없음")로 위장하지 않고 사유로 던진다(조용한 폴백 금지).
  const included = Array.isArray(body.sections_included) ? (body.sections_included as unknown[]) : null;
  if (included === null) throw new Error('surface 응답에 sections_included 가 없다(계약 불일치)');
  const section = (key: string): Record<string, unknown> => {
    if (!included.includes(key)) throw new Error(`surface 섹션 ${key} 이 스냅샷에 없다(러너 export 미생성)`);
    const v = body[key];
    if (!v || typeof v !== 'object') throw new Error(`surface 섹션 ${key} 형상 오류`);
    const rec = v as Record<string, unknown>;
    if (typeof rec.error === 'string' && rec.error) throw new Error(`surface 섹션 ${key}: ${rec.error}`);
    return rec;
  };
  const candidates = collectSymbols(section('candidates').items);
  const watchRows = section('watchlist').rows;
  const watchlist = new Set<string>();
  if (Array.isArray(watchRows)) {
    for (const row of watchRows) {
      if (!row || typeof row !== 'object') continue;
      const r = row as Record<string, unknown>;
      if (r.active === false) continue;
      const sym = r.symbol;
      if (typeof sym === 'string' && sym.trim()) watchlist.add(sym.trim().toUpperCase());
    }
  }
  const positions = collectSymbols(section('positions').rows);
  return { candidates, watchlist, positions };
}


export interface SymbolPresentation {
  symbol: string;
  display_name: string;
  market: string;
  exchange: string;
  sector: string | null;
  industry?: string | null;
  homepage_url?: string | null;
  logo_url?: string | null;
  favicon_url?: string | null;
  favicon_fallback_url?: string | null;
  icon_source: 'LOGO_URL' | 'OFFICIAL_HOMEPAGE_FAVICON' | 'LOADLOGO_TICKER' | 'MONOGRAM';
  monogram: string;
  name_source: string;
}

export async function fetchSymbolPresentations(symbols: string[]): Promise<Record<string, SymbolPresentation>> {
  const unique = [...new Set(symbols.map((s) => s.trim().toUpperCase()).filter(Boolean))].slice(0, 100);
  if (unique.length === 0) return {};
  const url = '/api/symbol/presentation?symbols=' + encodeURIComponent(unique.join(','));
  const res = await fetch(url, { headers: { accept: 'application/json' }, cache: 'no-store' });
  if (!res.ok) throw new Error(url + ' → HTTP ' + res.status + ' ' + res.statusText);
  const body = (await res.json()) as { items?: SymbolPresentation[] };
  const out: Record<string, SymbolPresentation> = {};
  for (const row of body.items ?? []) {
    if (!row || !row.symbol) continue;
    out[row.symbol.toUpperCase()] = row;
  }
  return out;
}


export type RelationKind = 'sector' | 'ownership' | 'news' | 'etf';
export interface RelationPeerLite {
  symbol: string;
  name?: string;
  market?: string;
}
export interface StockRelationPayload {
  ok?: boolean;
  sector?: { peers?: RelationPeerLite[] };
  ownership?: { peers?: RelationPeerLite[] };
  news?: { peers?: RelationPeerLite[] };
  etf?: { memberships?: { peers?: RelationPeerLite[] }[] };
}

export async function fetchStockRelations(symbol: string, market: string): Promise<StockRelationPayload> {
  const url =
    '/api/stock/relations?symbol=' +
    encodeURIComponent(symbol.trim().toUpperCase()) +
    '&market=' +
    encodeURIComponent(market.trim().toUpperCase());
  const res = await fetch(url, { headers: { accept: 'application/json' }, cache: 'no-store' });
  if (!res.ok) throw new Error(url + ' → HTTP ' + res.status + ' ' + res.statusText);
  const body = (await res.json()) as StockRelationPayload;
  if (body.ok === false) throw new Error('relation payload rejected');
  return body;
}
