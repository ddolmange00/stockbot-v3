/**
 * 브리핑 › 시장 지도의 보기 둘 — 지도(트리맵) · 흐름(흐름 지도, 로테이션 히트맵 · 분기 펀드는 흐름 안의 표시 전환). 2026-10-21 정민님
 * "시장지도에도 흐름이 있는데 흐름·회전 탭이 왜 또 있지" — 옛 흐름·회전 탭(같은 MapTab 을 두 번 마운트)을 지웠다. 보기는 주소 `?view=`
 * 와 브라우저 저장(편의 상태) 한 열쇠에 둔다.
 */
import { readString, writeString } from '../../storage';

export type MapView = 'map' | 'flow';

export const MAP_VIEWS: readonly { id: MapView; label: string }[] = [
  { id: 'map', label: '지도' },
  { id: 'flow', label: '흐름' },
];

const KEY = 'atlas.mapView';
/** 2026-10-21 전 열쇠(저장 도우미 밖) — 한 열쇠만 남기려 쓸 때 지운다. */
const OLD_KEY = 'ddolx.atlas.mapView';

function isView(v: string | null): v is MapView {
  return v === 'map' || v === 'flow';
}

/**
 * 처음 보기 — 주소 `?view=` → 흐름 진입 주소(`/brief/map/:시장(/:이름)` = 다른 화면이 흐름 지도 자리를 맡김) → 기억한 보기 → 지도.
 * 옛 기억값 `rotation`(로테이션은 이제 흐름의 표시 전환)은 흐름.
 */
export function mapViewOf(query: string | null, kept: string | null, deepLink: boolean): MapView {
  if (isView(query)) return query;
  if (deepLink) return 'flow';
  if (kept === 'rotation') return 'flow';
  return isView(kept) ? kept : 'map';
}

export function loadMapView(deepLink: boolean): MapView {
  const query = typeof location === 'undefined' ? null : new URLSearchParams(location.search).get('view');
  return mapViewOf(query, readString(KEY), deepLink);
}

/** 고른 보기 — 저장 + 주소 `?view=`(히스토리를 늘리지 않음, 다른 쿼리는 그대로). */
export function saveMapView(view: MapView): void {
  writeString(KEY, view);
  try {
    localStorage.removeItem(OLD_KEY);
  } catch {
    /* 저장소를 못 쓰면 지울 것도 없다 */
  }
  if (typeof location === 'undefined') return;
  const params = new URLSearchParams(location.search);
  params.set('view', view);
  history.replaceState(history.state, '', `${location.pathname}?${params}`);
}
