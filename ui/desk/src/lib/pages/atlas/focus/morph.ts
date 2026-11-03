/**
 * 시장 지도 → 관계망 전환(2026-11-03 정민님 시안 A "이어 붙이기") — 수치 · 기하는 순수 함수(시험 대상), DOM 은 대역 하나(`mountGhost`).
 *
 * 1. 누른 원이 그대로 관계망 가운데 노드가 된다 — 자리 · 크기가 함께 320ms, 화면 위 이동 곡선(--ease-move). 캔버스 · SVG 안 원은
 *    view-transition 이름을 받을 수 없어(상자만) FLIP 대역이 옮긴다: 누른 원의 화면 자리에 같은 칠의 fixed HTML 원을 놓고, 관계망을 가운데
 *    노드를 감춘 채 붙이고, 가운데 노드 자리를 잰 뒤 대역을 transform(이동 · 크기)만으로 옮기고, 진짜 노드를 보이며 대역을 지운다.
 *    돌아갈 때는 같은 짝을 거꾸로(가운데 노드 → 그 종목 원).
 * 2. 나머지 지도는 제자리에서 흐려진다(투명도만, --ease-out, 250ms).
 * 3. 이웃 노드 · 선이 가운데에서 제자리로 퍼진다(12ms 엇갈림, ease-out-quint, 전체 300ms 안) — RelationFocus.
 * 4. 관계 목록 줄이 오른쪽 12px 에서 밀려 들어온다(18ms 엇갈림, 줄마다 220ms).
 * 모션 줄이기 = 움직임 없이 150ms 교차 페이드. 숨김은 애니메이션 채움으로만 건다 — 전환이 돌지 않으면(애니메이션 없음 · 숨은 탭) 내용은 그냥 보인다.
 * 중간에 뒤로 = 돌고 있는 애니메이션을 그 자리에서 거꾸로(Animation.reverse — 지금 값에서 되돌아간다, 튀지 않는다).
 * 페이지 이동 전환(motion.css `html.vt-nav`)은 경로가 바뀔 때만 — 지도 ↔ 관계망은 같은 경로의 쿼리라 걸리지 않는다(router.navigate).
 */
import type { AtlasMarket } from '../../../data/atlas';

/** 시간(ms) — 데스크 모션 계약(motion.css) 안의 값. 가운데로 옮겨 가는 320ms 만 300ms 상한의 설명용 예외(대상이 어디로 갔는지 보여 준다). */
export const MOTION = {
  /** 누른 원 → 가운데 노드. */
  move: 320,
  /** 지도 흐려짐 · 다시 나타남. */
  fade: 250,
  /** 이웃 퍼짐 전체. */
  bloom: 300,
  /** 이웃 사이 엇갈림(많으면 줄인다 — bloomTiming). */
  stagger: 12,
  /** 이웃 하나의 가장 짧은 길이. */
  bloomMin: 180,
  /** 목록 줄 하나 · 줄 사이 · 밀려 오는 거리(px). */
  row: 220,
  rowStagger: 18,
  rowShift: 12,
  /** 엇갈림을 거는 줄 수 — 그 뒤 줄은 마지막 지연으로(30줄이 0.5초 넘게 늦지 않게). */
  rowCap: 12,
  /** 머리 · 범례 · 가운데 이름이 나타남 · 그 지연(대역이 반쯤 왔을 때). */
  chrome: 200,
  chromeDelay: 120,
  /** 돌아갈 때 관계망이 흐려짐 · 지도가 나타나기 시작하는 지연. */
  out: 200,
  backDelay: 60,
  /** 모션 줄이기 — 교차 페이드만. */
  reduce: 150,
  /** 이웃 · 가운데 노드가 자라기 시작하는 크기(scale(0) 금지). */
  from: 0.9,
} as const;

/** 곡선 — motion.css 와 같은 값. UI 에 ease-in 없음. */
export const EASE = {
  move: 'cubic-bezier(0.77, 0, 0.175, 1)',
  out: 'cubic-bezier(0.23, 1, 0.32, 1)',
  quint: 'cubic-bezier(0.22, 1, 0.36, 1)',
} as const;

/** 전환 애니메이션 표지(Animation.id) — 되돌릴 때 이것만 모은다(마우스 올림 같은 CSS 전환은 건드리지 않는다). */
export const FX_ID = 'map-focus';

/** 화면(뷰포트) 상자, px. */
export interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
}

/** 대역이 흉내 낼 표지 — 화면 자리와 칠(CSS 값 그대로: 바탕 · 테두리 그림자 · 모서리). */
export interface Mark {
  box: Box;
  background: string;
  shadow: string;
  radius: string;
}

export function boxCenter(b: Box): { x: number; y: number } {
  return { x: b.x + b.w / 2, y: b.y + b.h / 2 };
}

/**
 * FLIP 의 뒤집기 — `to` 상자에 놓인 요소를 `from` 상자처럼 보이게 하는 이동 · 크기(가운데 원점). 대역은 도착 자리에 놓고 이 값에서
 * 출발해 `translate(0) scale(1)` 로 간다(크기 0 상자는 크기를 바꾸지 않는다).
 */
export function flip(from: Box, to: Box): { dx: number; dy: number; sx: number; sy: number } {
  const f = boxCenter(from);
  const t = boxCenter(to);
  return { dx: f.x - t.x, dy: f.y - t.y, sx: to.w > 0 ? from.w / to.w : 1, sy: to.h > 0 ? from.h / to.h : 1 };
}

export function flipTransform(from: Box, to: Box): string {
  const d = flip(from, to);
  return `translate(${d.dx}px, ${d.dy}px) scale(${d.sx}, ${d.sy})`;
}

/**
 * 대역 세 층의 키프레임. 틀(wrap)은 `to` 자리에 놓여 `from` 가운데에서 제자리로 옮겨 가고(이동만), 그 안에서 출발 모양(src, `from` 크기)은
 * 도착 크기로 바뀌며 사라지고 도착 모양(dst, `to` 크기)은 출발 크기에서 제 크기로 오며 나타난다 — 처음 · 끝 장면이 진짜 표지와 같은 크기 ·
 * 칠이라 바꿔 끼울 때 이음매가 없다. 크기 · 자리는 transform, 바뀌어 끼는 것은 opacity 만.
 */
export function ghostFrames(from: Box, to: Box): { wrap: Keyframe[]; src: Keyframe[]; dst: Keyframe[] } {
  const d = flip(from, to);
  const back = flip(to, from);
  return {
    wrap: [{ transform: `translate(${d.dx}px, ${d.dy}px)` }, { transform: 'translate(0px, 0px)' }],
    src: [
      { offset: 0, transform: 'scale(1, 1)', opacity: 1 },
      { offset: 0.3, opacity: 1 },
      { offset: 0.8, opacity: 0 },
      { offset: 1, transform: `scale(${back.sx}, ${back.sy})`, opacity: 0 },
    ],
    dst: [
      { offset: 0, transform: `scale(${d.sx}, ${d.sy})`, opacity: 0 },
      { offset: 0.3, opacity: 0 },
      { offset: 0.8, opacity: 1 },
      { offset: 1, transform: 'scale(1, 1)', opacity: 1 },
    ],
  };
}

/**
 * 모양이 바뀌는 대역(트리맵 종목 칸 → 가운데 노드 원, 2026-11-03)의 만나는 정사각형 한 변 — 출발 · 도착 크기(넓이의 제곱근)의 기하 평균.
 * 두 층이 이 정사각형에서 바꿔 끼므로, 크게 늘어난 원(타원) · 크게 줄어든 칸을 보이지 않는다.
 */
export function meetSide(from: Box, to: Box): number {
  return Math.sqrt(Math.sqrt(Math.max(0, from.w * from.h)) * Math.sqrt(Math.max(0, to.w * to.h)));
}

const ratio = (a: number, b: number) => (b > 0 ? a / b : 1);

/**
 * 모양이 바뀌는 대역의 키프레임 — 틀은 ghostFrames 와 같이 옮겨 가고(이동만), 안의 두 층은 가운데쯤(0.45) 같은 정사각형(meetSide)에서 만난다:
 * 출발 모양(src — 칸, 모서리 4px)은 제 크기에서 그 정사각형으로 줄며(가로 · 세로 따로) 사라지고, 도착 모양(dst — 원)은 그 정사각형에서
 * 제 크기로 오며 나타난다. 칸이 정사각형 쪽으로 모이며 원으로 바뀌어 보인다. transform(크기) · opacity 만. 거꾸로(원 → 칸)도 같은 식.
 */
export function shapeFrames(from: Box, to: Box): { wrap: Keyframe[]; src: Keyframe[]; dst: Keyframe[] } {
  const d = flip(from, to);
  const m = meetSide(from, to);
  const scale = (x: number, y: number) => `scale(${x}, ${y})`;
  return {
    wrap: [{ transform: `translate(${d.dx}px, ${d.dy}px)` }, { transform: 'translate(0px, 0px)' }],
    src: [
      { offset: 0, transform: scale(1, 1), opacity: 1 },
      { offset: 0.2, opacity: 1 },
      { offset: 0.45, transform: scale(ratio(m, from.w), ratio(m, from.h)) },
      { offset: 0.6, opacity: 0 },
      { offset: 1, transform: scale(ratio(to.w, from.w), ratio(to.h, from.h)), opacity: 0 },
    ],
    dst: [
      { offset: 0, transform: scale(ratio(m, to.w), ratio(m, to.h)), opacity: 0 },
      { offset: 0.3, opacity: 0 },
      { offset: 0.45, transform: scale(ratio(m, to.w), ratio(m, to.h)) },
      { offset: 0.7, opacity: 1 },
      { offset: 1, transform: scale(1, 1), opacity: 1 },
    ],
  };
}

/** 이웃 n 개가 퍼지는 시간 — 12ms 씩 엇갈리되 전체 300ms 안(많으면 엇갈림을 줄인다, 하나는 180ms 이상). */
export function bloomTiming(n: number): { stagger: number; duration: number } {
  if (n <= 1) return { stagger: 0, duration: MOTION.bloom };
  const stagger = Math.min(MOTION.stagger, (MOTION.bloom - MOTION.bloomMin) / (n - 1));
  return { stagger, duration: MOTION.bloom - stagger * (n - 1) };
}

/** 목록 i 번째 줄의 지연(엇갈림은 앞 rowCap 줄까지). */
export function rowDelay(i: number): number {
  return Math.min(Math.max(0, i), MOTION.rowCap) * MOTION.rowStagger;
}

/**
 * 전환 방식:
 * - instant — 돌리지 않는다(첫 진입 · 새로고침 · 공유 링크 · 숨은 탭 · 브라우저가 Web Animations 를 못 함). 바로 바꾼다.
 * - fade — 모션 줄이기: 움직임 없이 150ms 교차 페이드만.
 * - morph — 누른 원과 가운데 노드를 둘 다 잴 수 있으면 대역이 옮겨 가고(flight), 아니면(그림에 없는 종목 · 트리맵) 지도가 흐려지며
 *   가운데 노드가 제자리에서 나타나고 이웃이 퍼진다.
 */
export type MorphPlan = { kind: 'instant' } | { kind: 'fade'; ms: number } | { kind: 'morph'; flight: boolean };

export function morphPlan(o: { animate: boolean; reduced: boolean; from: Box | null; to: Box | null }): MorphPlan {
  if (!o.animate) return { kind: 'instant' };
  if (o.reduced) return { kind: 'fade', ms: MOTION.reduce };
  const ok = (b: Box | null) => b !== null && b.w > 0 && b.h > 0 && Number.isFinite(b.x) && Number.isFinite(b.y);
  return { kind: 'morph', flight: ok(o.from) && ok(o.to) };
}

// ─── DOM(브라우저에서만) ───

/** 이 요소에 전환 애니메이션을 건다(표지 FX_ID). Web Animations 가 없으면 null — 내용은 그대로 보인다. */
export function fx(el: Element | null | undefined, frames: Keyframe[], opts: KeyframeAnimationOptions): Animation | null {
  if (!el || typeof (el as HTMLElement).animate !== 'function') return null;
  return (el as HTMLElement).animate(frames, { ...opts, id: FX_ID });
}

/** 이 뿌리들 안의 전환 애니메이션(되돌리기 · 정리용). */
export function fxAnimations(...roots: (Element | null | undefined)[]): Animation[] {
  const out: Animation[] = [];
  for (const r of roots) {
    if (!r || typeof r.getAnimations !== 'function') continue;
    for (const a of r.getAnimations({ subtree: true })) if (a.id === FX_ID) out.push(a);
  }
  return out;
}

/** 요소의 지금 화면 자리 · 칠(관계망 가운데 노드). */
export function markOf(el: Element): Mark {
  const r = el.getBoundingClientRect();
  const cs = getComputedStyle(el);
  return { box: { x: r.left, y: r.top, w: r.width, h: r.height }, background: cs.backgroundColor, shadow: cs.boxShadow === 'none' ? '' : cs.boxShadow, radius: cs.borderRadius || '50%' };
}

/**
 * FLIP 대역 — `to` 자리에 fixed 로 놓고 `from` 에서 출발한다(320ms 이동 곡선). 출발은 흐름 지도의 원 또는 트리맵의 종목 칸(모서리 4px). 끝나도 채움으로 남는다(호출자가 진짜 노드를 보이며 지운다).
 * 머리 줄(--z-masthead) 아래 층 — 머리 밑으로 지나가면 머리에 가린다.
 */
export function mountGhost(from: Mark, to: Mark): { el: HTMLElement; anims: Animation[] } | null {
  if (typeof document === 'undefined' || typeof document.body.animate !== 'function') return null;
  // 같은 모양(원 → 원)은 크기만, 다른 모양(트리맵 칸 → 원 · 그 거꾸로)은 가운데 정사각형에서 바꿔 낀다.
  const f = from.radius === to.radius ? ghostFrames(from.box, to.box) : shapeFrames(from.box, to.box);
  const wrap = document.createElement('div');
  wrap.setAttribute('aria-hidden', 'true');
  Object.assign(wrap.style, {
    position: 'fixed',
    left: `${to.box.x}px`,
    top: `${to.box.y}px`,
    width: `${to.box.w}px`,
    height: `${to.box.h}px`,
    pointerEvents: 'none',
    zIndex: 'calc(var(--z-masthead) - 1)',
  });
  const layer = (m: Mark) => {
    const d = document.createElement('div');
    Object.assign(d.style, {
      position: 'absolute',
      left: '50%',
      top: '50%',
      width: `${m.box.w}px`,
      height: `${m.box.h}px`,
      marginLeft: `${-m.box.w / 2}px`,
      marginTop: `${-m.box.h / 2}px`,
      borderRadius: m.radius,
      background: m.background,
      boxShadow: m.shadow,
    });
    return d;
  };
  const src = layer(from);
  const dst = layer(to);
  wrap.append(src, dst);
  document.body.append(wrap);
  const opts: KeyframeAnimationOptions = { duration: MOTION.move, easing: EASE.move, fill: 'both', id: FX_ID };
  return { el: wrap, anims: [wrap.animate(f.wrap, opts), src.animate(f.src, opts), dst.animate(f.dst, opts)] };
}

/**
 * 지도 보기 ↔ 지도 탭(MapTab) 사이의 다리 — 화면 상태일 뿐 값이 아니다.
 * - `locate` = 지금 보이는 지도 보기가 등록: 그 종목 표지의 화면 자리 · 칠(그림에 없으면 null). `select` = 돌아오는 길이면 그 종목을 고른 채로.
 * - `open` = 지도 탭이 등록: 지도 보기가 종목 누름을 넘긴다(누른 순간 잰 표지와 함께).
 * - `active` = 관계망이 열려 있음(지도 보기의 Esc = 위로 · 단축키가 비켜 준다).
 */
class MapFocusBridge {
  locate: ((market: AtlasMarket, code: string, select: boolean) => Mark | null) | null = null;
  open: ((market: AtlasMarket, code: string, from: Mark | null) => void) | null = null;
  active = false;
  private pressed: { key: string; mark: Mark; at: number } | null = null;

  /** 누른 표지를 맡긴다(주소가 바뀌어 관계망이 열릴 때 꺼내 쓴다). */
  press(market: AtlasMarket, code: string, mark: Mark | null): void {
    this.pressed = mark ? { key: `${market}:${code}`, mark, at: performance.now() } : null;
  }

  /** 열 때의 출발 표지 — 방금 누른 것(1초 안 · 같은 종목), 없으면 지금 그림에서 찾는다. */
  take(market: AtlasMarket, code: string | null): Mark | null {
    const p = this.pressed;
    this.pressed = null;
    if (code === null) return null;
    if (p && p.key === `${market}:${code}` && performance.now() - p.at < 1000) return p.mark;
    return this.locate?.(market, code, false) ?? null;
  }
}

export const mapFocus = new MapFocusBridge();
