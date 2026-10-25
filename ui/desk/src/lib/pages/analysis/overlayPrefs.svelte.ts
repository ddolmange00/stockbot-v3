/**
 * 차트 겹침 토글(이 뷰어의 편의 상태) — 종합·차트 탭이 같은 선택을 쓰고, 브라우저 저장소에 남긴다(실패하면 기본값).
 * 값은 서버 `overlays` 뿐이고 이것은 무엇을 그릴지만 정한다.
 */
import { readJson, writeString } from '../../storage';
import type { OverlayShow } from './CandleChart.svelte';

// 2026-10-25 정민님 "기술지표를 굳이 보여줄 필요가 있나": RSI · MACD 창 기본 끔 — 저장값 열쇠를 바꿔 옛 선택(켬)이 새 기본을 덮지 않게
// 한 번 새 기본으로 시작한다(지표 단추로 다시 켤 수 있다).
const KEY = 'analysis.overlays.v3';
/** v3 전의 저장 자리 — 읽어서 이동평균·볼린저·지수선만 끈 뒤 v3 로 옮긴다(2026-10-26). */
const KEY_V2 = 'analysis.overlays.v2';
/**
 * 2026-10-03: 지지·저항은 존 상자가 기본, 옛 단일 선(스윙)은 토글로 남긴다.
 * 시장구조(구조 표식·오더블록·FVG, DAT-25 관측 전용)는 기본 꺼짐.
 * 2026-10-04: 지수 이동평균(기본 꺼짐 — 단순 이동평균이 기본)과 차트 패턴(관측 전용, 기본 켜짐)을 더했다.
 * 2026-10-11 STR-31 §6: 셋업(러너가 매매하는 셋업의 기하)을 더해 기본 켬, 차트 패턴은 기본 끔(매매 규칙 아님).
 * 2026-10-18 DESK-1018 §3.6: 세션 VWAP · 그 ±1σ/±2σ 띠 · 앵커드 VWAP(서버 값) — 기본 끔.
 * 2026-10-18 정민님: CVD 창(가격 아래, 실측 · 근사) — 기본 켬.
 * 2026-10-26 정민님("기술지표는 아직도 떠있네"): 이동평균 기본 끔 — 저장된 선택도 한 번 끈다(KEY_V2 → KEY). 지표 창에서 다시 켤 수 있다.
 */
const DEFAULT: Required<OverlayShow> = {
  ma: false,
  bollinger: false,
  profile: false,
  swings: false,
  zones: true,
  range: false,
  structure: false,
  orderBlocks: false,
  fvg: false,
  ema: false,
  patterns: false,
  setups: true,
  rsi: false,
  macd: false,
  vwap: false,
  vwapBands: false,
  avwap: false,
  cvd: true,
};

/** 나중에 생긴 토글 — 옛 저장값에는 없다. */
const LATER = ['zones', 'structure', 'orderBlocks', 'fvg', 'ema', 'patterns', 'rsi', 'macd', 'setups', 'vwap', 'vwapBands', 'avwap', 'cvd'] as const;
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
 * 시장구조 토글이 없던 저장값은 기본(꺼짐). 셋업 토글이 없던 저장값(STR-31 전)은 셋업을 켜고 차트 패턴을 끈다(기본이 바뀐
 * 날의 이행 — 다시 켤 수 있다).
 */
export function migrateShow(saved: Saved | null): Required<OverlayShow> {
  if (!saved) return { ...DEFAULT };
  let merged = { ...DEFAULT, ...saved } as Required<OverlayShow>;
  if (typeof saved.setups !== 'boolean') merged = { ...merged, setups: true, patterns: false };
  if (typeof saved.zones === 'boolean') return merged;
  return { ...merged, swings: false, zones: true };
}

/** v3 저장값, 없으면 v2 저장값에서 기술지표 선(이동평균 · 볼린저 · 지수선)만 끈 것. */
function initialShow(): Required<OverlayShow> {
  const v3 = readJson(KEY, isShow);
  if (v3) return migrateShow(v3);
  const v2 = readJson(KEY_V2, isShow);
  return v2 ? { ...migrateShow(v2), ma: false, bollinger: false, ema: false } : migrateShow(null);
}

export const overlayPrefs = $state<Required<OverlayShow>>(initialShow());

export function toggleOverlay(key: keyof OverlayShow): void {
  overlayPrefs[key] = !overlayPrefs[key];
  writeString(KEY, JSON.stringify({ ...overlayPrefs }));
}
