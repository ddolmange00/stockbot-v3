/**
 * ⑩ 데스크 노출 수요(정민님 결정 2026-10-13 — 02 `ui_demand.v2`, 서버 `surface_http::live` `expose`): 데스크 목록에 보이는 종목(LIST →
 * EXPOSED)과 검색 상위 결과(SEARCH)를 수집기가 1분봉으로 받게 알린다. 화면 부품마다 자기 목록을 등록하고(부품을 닫으면 빈 목록), Worker 는
 * 출처마다 등록 순서대로 합친 목록을 한 메시지로 보낸다 — 서버는 연결마다 출처별 집합을 통째로 바꾼다. 같은 종목은 한 번, 출처 상한(목록 60 ·
 * 검색 10)에서 자른다. 순수 함수 — 판정 없음.
 */

export type ExposeSource = 'LIST' | 'SEARCH';

export interface ExposedItem {
  market: 'KR' | 'US';
  symbol: string;
  venue?: string;
}

/** 출처별 상한 — 서버(`UI_DEMAND_EXPOSED_MAX` · `UI_DEMAND_SEARCH_MAX`)와 같다. */
export const EXPOSE_CAP: Readonly<Record<ExposeSource, number>> = { LIST: 60, SEARCH: 10 };

/** 국장 6자리 코드(첫 글자 숫자) · 미장 티커(대문자로 시작, 대문자·숫자·`.`·`-`, 10자 이하) — 서버 `valid_symbol` 과 같은 모양. */
const KR_CODE = /^[0-9][0-9A-Z]{5}$/;
const US_TICKER = /^[A-Z][A-Z0-9.-]{0,9}$/;

export function exposable(item: ExposedItem): boolean {
  const symbol = item.symbol.trim().toUpperCase();
  return item.market === 'KR' ? KR_CODE.test(symbol) : US_TICKER.test(symbol);
}

/** 부품별 목록(등록 순서) → 출처 하나의 합집합(같은 종목 한 번, 상한에서 자름). */
export function unionOf(owners: ReadonlyMap<string, readonly ExposedItem[]>, source: ExposeSource): ExposedItem[] {
  const out: ExposedItem[] = [];
  const seen = new Set<string>();
  for (const items of owners.values()) {
    for (const item of items) {
      if (!exposable(item)) continue;
      const symbol = item.symbol.trim().toUpperCase();
      const key = `${item.market}/${symbol}`;
      if (seen.has(key)) continue;
      seen.add(key);
      out.push(item.venue ? { market: item.market, symbol, venue: item.venue } : { market: item.market, symbol });
      if (out.length >= EXPOSE_CAP[source]) return out;
    }
  }
  return out;
}

/** 보낸 목록과 같은가(순서 포함) — 같으면 다시 보내지 않는다. */
export function sameItems(a: readonly ExposedItem[] | null, b: readonly ExposedItem[]): boolean {
  return a !== null && a.length === b.length && a.every((x, i) => x.market === b[i].market && x.symbol === b[i].symbol && (x.venue ?? null) === (b[i].venue ?? null));
}
