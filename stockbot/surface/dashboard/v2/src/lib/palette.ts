// 섹터 색 — 결정적(해시) 이지만 "무작위" 로 보이지 않게 채도·명도를 고정한다.
//  · 색상(hue) = 섹터 **이름** 해시 → 황금각 분산. 같은 업종은 KOSPI/KOSDAQ 양쪽에서 같은 색상.
//  · 소속판은 채도·명도로 구분한다(KOSPI 밝게 / KOSDAQ 낮게).
//  · US 는 섹터가 아직 수집되지 않아 업종색을 주지 않는다 — 거래소별 무채색 계열로만 구분한다.

export type Rgb = [number, number, number];

const GOLDEN_ANGLE_DEG = 137.50776405003785;

function fnv1a(key: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < key.length; i++) {
    h ^= key.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

function hslToRgb(h: number, s: number, l: number): Rgb {
  const hp = (((h % 360) + 360) % 360) / 60;
  const c = (1 - Math.abs(2 * l - 1)) * s;
  const x = c * (1 - Math.abs((hp % 2) - 1));
  let r = 0;
  let g = 0;
  let b = 0;
  if (hp < 1) [r, g, b] = [c, x, 0];
  else if (hp < 2) [r, g, b] = [x, c, 0];
  else if (hp < 3) [r, g, b] = [0, c, x];
  else if (hp < 4) [r, g, b] = [0, x, c];
  else if (hp < 5) [r, g, b] = [x, 0, c];
  else [r, g, b] = [c, 0, x];
  const m = l - c / 2;
  return [
    Math.round((r + m) * 255),
    Math.round((g + m) * 255),
    Math.round((b + m) * 255),
  ];
}

export interface Hsl {
  h: number;
  s: number;
  l: number;
}

/** 섹터 이름/시장/코드 → 고정 HSL. KOSPI(0xxx)/KOSDAQ(1xxx) 는 같은 업종명이면 같은 색상. */
export function sectorHsl(name: string, market: 'KR' | 'US', code: string): Hsl {
  if (market === 'US') {
    // 거래소 5종 — 업종 정보가 없다는 사실을 색으로도 드러낸다(청회색 저채도).
    const step = fnv1a(code) % 5;
    return { h: 198 + step * 9, s: 0.17, l: 0.52 };
  }
  const base = name.replace(/\s+/g, '');
  const idx = fnv1a(base) % 997;
  const h = (idx * GOLDEN_ANGLE_DEG) % 360;
  const kosdaq = code.startsWith('1');
  return kosdaq ? { h, s: 0.4, l: 0.46 } : { h, s: 0.58, l: 0.61 };
}

export function sectorRgb(name: string, market: 'KR' | 'US', code: string): Rgb {
  const { h, s, l } = sectorHsl(name, market, code);
  return hslToRgb(h, s, l);
}

/** 시총 미수집 종목 — 같은 색상 계열이되 확연히 탈색·어둡게 해서 "값 없음"을 눈으로 구분시킨다. */
export function mutedRgb(hsl: Hsl): Rgb {
  return hslToRgb(hsl.h, hsl.s * 0.22, hsl.l * 0.72);
}

export function nodeRgb(hsl: Hsl, mcapKnown: boolean): Rgb {
  if (!mcapKnown) return mutedRgb(hsl);
  return hslToRgb(hsl.h, Math.min(1, hsl.s * 1.05), Math.min(0.88, hsl.l * 1.12));
}

export function cssRgb(rgb: Rgb, alpha = 1): string {
  return alpha >= 1
    ? `rgb(${rgb[0]} ${rgb[1]} ${rgb[2]})`
    : `rgb(${rgb[0]} ${rgb[1]} ${rgb[2]} / ${alpha})`;
}
