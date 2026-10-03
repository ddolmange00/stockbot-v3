/**
 * 차트 겹침 토글(이 뷰어의 편의 상태) — 종합·차트 탭이 같은 선택을 쓰고, 브라우저 저장소에 남긴다(실패하면 기본값).
 * 값은 서버 `overlays` 뿐이고 이것은 무엇을 그릴지만 정한다.
 */
import { readJson, writeString } from '../../storage';
import type { OverlayShow } from './CandleChart.svelte';

const KEY = 'analysis.overlays';
/** 2026-10-03: 지지·저항은 존 상자가 기본, 옛 단일 선(스윙)은 토글로 남긴다. */
const DEFAULT: Required<OverlayShow> = { ma: true, bollinger: false, profile: false, swings: false, zones: true, range: false };

type Saved = Omit<Required<OverlayShow>, 'zones'> & { zones?: boolean };

function isShow(value: unknown): value is Saved {
  const v = value as Record<string, unknown>;
  return (
    typeof value === 'object' &&
    value !== null &&
    (['ma', 'bollinger', 'profile', 'swings', 'range'] as const).every((k) => typeof v[k] === 'boolean') &&
    (v.zones === undefined || typeof v.zones === 'boolean')
  );
}

/** 저장값 → 선택. 존 토글이 없던 옛 저장값은 존을 켜고 옛 단일 선을 끈다(선이 상자로 바뀐 날의 이행 — 다시 켤 수 있다). */
export function migrateShow(saved: Saved | null): Required<OverlayShow> {
  if (!saved) return { ...DEFAULT };
  if (typeof saved.zones === 'boolean') return { ...DEFAULT, ...saved, zones: saved.zones };
  return { ...DEFAULT, ...saved, swings: false, zones: true };
}

export const overlayPrefs = $state<Required<OverlayShow>>(migrateShow(readJson(KEY, isShow)));

export function toggleOverlay(key: keyof OverlayShow): void {
  overlayPrefs[key] = !overlayPrefs[key];
  writeString(KEY, JSON.stringify({ ...overlayPrefs }));
}
