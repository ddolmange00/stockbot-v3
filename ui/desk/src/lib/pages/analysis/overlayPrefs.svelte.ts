/**
 * 차트 겹침 토글(이 뷰어의 편의 상태) — 종합·차트 탭이 같은 선택을 쓰고, 브라우저 저장소에 남긴다(실패하면 기본값).
 * 값은 서버 `overlays` 뿐이고 이것은 무엇을 그릴지만 정한다.
 */
import { readJson, writeString } from '../../storage';
import type { OverlayShow } from './CandleChart.svelte';

const KEY = 'analysis.overlays';
/**
 * 2026-10-03: 지지·저항은 존 상자가 기본, 옛 단일 선(스윙)은 토글로 남긴다.
 * 시장구조(구조 표식·오더블록·FVG, DAT-25 관측 전용)는 기본 꺼짐.
 * 2026-10-04: 지수 이동평균(기본 꺼짐 — 단순 이동평균이 기본)과 차트 패턴(관측 전용, 기본 켜짐)을 더했다.
 */
const DEFAULT: Required<OverlayShow> = {
  ma: true,
  bollinger: false,
  profile: false,
  swings: false,
  zones: true,
  range: false,
  structure: false,
  orderBlocks: false,
  fvg: false,
  ema: false,
  patterns: true,
  rsi: true,
  macd: true,
};

/** 나중에 생긴 토글 — 옛 저장값에는 없다. */
const LATER = ['zones', 'structure', 'orderBlocks', 'fvg', 'ema', 'patterns', 'rsi', 'macd'] as const;
type Later = (typeof LATER)[number];
type Saved = Omit<Required<OverlayShow>, Later> & Partial<Pick<Required<OverlayShow>, Later>>;

function isShow(value: unknown): value is Saved {
  const v = value as Record<string, unknown>;
  return (
    typeof value === 'object' &&
    value !== null &&
    (['ma', 'bollinger', 'profile', 'swings', 'range'] as const).every((k) => typeof v[k] === 'boolean') &&
    LATER.every((k) => v[k] === undefined || typeof v[k] === 'boolean')
  );
}

/**
 * 저장값 → 선택. 존 토글이 없던 옛 저장값은 존을 켜고 옛 단일 선을 끈다(선이 상자로 바뀐 날의 이행 — 다시 켤 수 있다).
 * 시장구조 토글이 없던 저장값은 기본(꺼짐).
 */
export function migrateShow(saved: Saved | null): Required<OverlayShow> {
  if (!saved) return { ...DEFAULT };
  const merged = { ...DEFAULT, ...saved } as Required<OverlayShow>;
  if (typeof saved.zones === 'boolean') return merged;
  return { ...merged, swings: false, zones: true };
}

export const overlayPrefs = $state<Required<OverlayShow>>(migrateShow(readJson(KEY, isShow)));

export function toggleOverlay(key: keyof OverlayShow): void {
  overlayPrefs[key] = !overlayPrefs[key];
  writeString(KEY, JSON.stringify({ ...overlayPrefs }));
}
