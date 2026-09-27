/**
 * 차트 겹침 토글(이 뷰어의 편의 상태) — 종합·차트 탭이 같은 선택을 쓰고, 브라우저 저장소에 남긴다(실패하면 기본값).
 * 값은 서버 `overlays` 뿐이고 이것은 무엇을 그릴지만 정한다.
 */
import { readJson, writeString } from '../../storage';
import type { OverlayShow } from './CandleChart.svelte';

const KEY = 'analysis.overlays';
const DEFAULT: Required<OverlayShow> = { ma: true, bollinger: false, profile: false, swings: true, range: false };

function isShow(value: unknown): value is Required<OverlayShow> {
  return (
    typeof value === 'object' &&
    value !== null &&
    (['ma', 'bollinger', 'profile', 'swings', 'range'] as const).every((k) => typeof (value as Record<string, unknown>)[k] === 'boolean')
  );
}

export const overlayPrefs = $state<Required<OverlayShow>>({ ...(readJson(KEY, isShow) ?? DEFAULT) });

export function toggleOverlay(key: keyof OverlayShow): void {
  overlayPrefs[key] = !overlayPrefs[key];
  writeString(KEY, JSON.stringify({ ...overlayPrefs }));
}
