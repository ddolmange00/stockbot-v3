/**
 * 흐름 지도 캔버스 엔진(plan/UI.md §5.7.1) — 그림과 전환만. 값은 받은 그대로 좌표에 올린다(계산·판정 없음).
 *
 * - 축: x = 긴 창 부모 대비 %p, y = 짧은 창 부모 대비 %p. 가운데 십자(0, 0) = 기준(부모). 범위는 보이는 값의 최대 절댓값으로 대칭.
 * - 원 넓이 ∝ 시총(종목) · 시총 합(섹터·분야) — 서버 값의 그림 크기일 뿐(비중 % 는 §21.3 I 생산자 뒤).
 * - 들어가기·나오기 = 묶음 확대(대표님 2026-10-08 시안 A 채택, 1.4배 느리게): 카메라가 누른 원으로 들어가 안의 구성이 시총 크기로
 *   묶여 보이고, 그 원이 새 그래프의 가운데 십자(기준)로 줄며 자식들이 제자리로 흩어진다. 나올 때는 거꾸로.
 *   빌린 것: Vega·d3 Zoomable Circle Packing · d3.interpolateZoom(van Wijk·Nuij) — 출처 docs/research/prototypes/2026-10-08-rs-flow.html.
 * - 모션 줄이기면 짧은 교차 페이드. 전환 중 누르면 바로 끝난다.
 */

export interface SceneItem {
  key: string;
  name: string;
  /** 그림 좌표 값(%p) — null 이면 그리지 않는다(호출자가 "값 없음" 목록에 적는다). */
  x: number;
  y: number;
  /** 크기 원천(시총) — 없으면 가장 작은 원. */
  size: number | null;
  /** 색 기준 값(%p) — 부호 = 색, 크기 = 진하기. null = 회색. 회전 보기는 `quad` 가 색을 정하고 이 값은 이름 아래 글자에만 쓴다. */
  tone: number | null;
  /** 회전 보기만: 그 세션의 서버 사분면 코드 — 원 색 = 사분면 바탕색(선도 = 상승색·침체 = 하락색·약화·개선 = 회색), 진하기 = 중심(100, 100)에서의 거리. null = 회색. */
  quad?: 'LEAD' | 'WEAK' | 'LAG' | 'IMPR' | null;
  /** 이름 아래 줄. */
  sub: string;
  /** 봇이 아는 종목(배포·후보·보유) — 바깥 점선 고리. */
  bot: boolean;
  /** 섹터 ETF 로 걸친 다른 섹터 수 — 원 둘레 작은 점. */
  spans: number;
  /** 묶음 단계에서 이름 아래 둘째 줄(시총 글자 등). */
  packSub: string;
  /** 지나온 자리(오래된 순, 마지막 = 지금 자리 앞 세션) — null 은 그 세션 값 없음(선을 끊는다). 회전 보기만. */
  tail?: ({ x: number; y: number } | null)[];
}

export interface Scene {
  key: string;
  /** 가운데 십자 이름(부모). */
  parentName: string;
  items: SceneItem[];
  /** 사분면 이름·뜻(부호 정의) — 오른쪽 위부터 시계 방향: 선도·약화·침체·개선. */
  quads: { lead: [string, string]; weak: [string, string]; lag: [string, string]; impr: [string, string] };
  axisNames: { x: string; y: string };
  /** 고정 범위 — 재생 중 축이 흔들리지 않게(회전 보기 = 공개 구간 전체 값으로 정한다). 없으면 항목 값으로. */
  dom?: { x0: number; x1: number; y0: number; y1: number };
  /** 축 글자의 기준(회전 보기 = 100: 눈금이 99·100·101 로 읽힌다). 없으면 0(부호 붙은 %p). */
  axisBase?: number;
}

type Dom = { x0: number; x1: number; y0: number; y1: number };
type Cam = { k: number; tx: number; ty: number };
interface Node {
  it: SceneItem;
  x: number;
  y: number;
  r: number;
  a: number;
  ov: boolean;
  tx: number;
  ty: number;
  tr: number;
  x0: number;
  y0: number;
  r0: number;
  px: number;
  py: number;
  pr: number;
  inten: number;
  col: number[];
  /** 범위 밖이라 가장자리에 붙였으면 그 방향(−1·0·1). */
  cx: number;
  cy: number;
}
interface Layer {
  scene: Scene;
  dom: Dom;
  axesA: number;
  cam: Cam | null;
  nodes: Node[];
}
interface Big {
  x: number;
  y: number;
  r: number;
  a: number;
  col: number[];
  inten: number;
  fillMul: number;
}
interface Trans {
  big: Big | null;
  labelsOK: boolean;
  oldOnTop?: boolean;
  overlay?: () => void;
  step: (now: number) => boolean;
}

const SLOW = 1.4;
const clamp = (v: number, a = 0, b = 1) => Math.max(a, Math.min(b, v));
const lerp = (a: number, b: number, t: number) => a + (b - a) * t;
const easeQuint = (x: number) => 1 - Math.pow(1 - clamp(x), 5);
const easeCubic = (x: number) => 1 - Math.pow(1 - clamp(x), 3);
const easeIO = (x: number) => {
  x = clamp(x);
  return x < 0.5 ? 4 * x * x * x : 1 - Math.pow(-2 * x + 2, 3) / 2;
};

function rgbOf(v: string, fb: number[]): number[] {
  const s = v.trim();
  const hex = s.match(/^#([0-9a-f]{6})$/i);
  if (hex) {
    const n = parseInt(hex[1], 16);
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
  }
  const m = s.match(/^rgba?\(\s*(\d+)[ ,]+(\d+)[ ,]+(\d+)/i);
  return m ? [Number(m[1]), Number(m[2]), Number(m[3])] : fb;
}
const rgba = (c: number[], a = 1) => `rgb(${c[0]} ${c[1]} ${c[2]} / ${a})`;
const mix = (a: number[], b: number[], t: number) => [Math.round(lerp(a[0], b[0], t)), Math.round(lerp(a[1], b[1], t)), Math.round(lerp(a[2], b[2], t))];

/** 원 묶음(가장 큰 원부터 원점에 가까운 빈자리로) — 묶음 단계 배치. 반환 = 상대 좌표와 감싸는 반지름. */
export function packCircles(rs: readonly number[]): { pos: { x: number; y: number }[]; R: number } {
  const order = rs.map((_, i) => i).sort((a, b) => rs[b] - rs[a]);
  const P: { x: number; y: number }[] = new Array(rs.length);
  const placed: { x: number; y: number; r: number }[] = [];
  order.forEach((i, n) => {
    const r = rs[i];
    if (n === 0) {
      P[i] = { x: 0, y: 0 };
      placed.push({ x: 0, y: 0, r });
      return;
    }
    let best: { x: number; y: number } | null = null;
    let bd = Infinity;
    for (const q of placed) {
      for (let a = 0; a < 48; a++) {
        const th = (a / 48) * Math.PI * 2;
        const x = q.x + (q.r + r + 1.5) * Math.cos(th);
        const y = q.y + (q.r + r + 1.5) * Math.sin(th);
        if (placed.some((o) => Math.hypot(o.x - x, o.y - y) < o.r + r + 1)) continue;
        const d = Math.hypot(x, y);
        if (d < bd) {
          bd = d;
          best = { x, y };
        }
      }
    }
    P[i] = best ?? { x: 0, y: 0 };
    placed.push({ ...P[i], r });
  });
  let ax = 0;
  let ay = 0;
  let aw = 0;
  for (const o of placed) {
    ax += o.x * o.r * o.r;
    ay += o.y * o.r * o.r;
    aw += o.r * o.r;
  }
  ax /= aw || 1;
  ay /= aw || 1;
  const pos = P.map((p) => ({ x: p.x - ax, y: p.y - ay }));
  const R = Math.max(1, ...rs.map((r, i) => Math.hypot(pos[i].x, pos[i].y) + r));
  return { pos, R };
}

/**
 * 대칭 범위(%p) — 값 대부분(절댓값 90% 지점의 1.6배, 그보다 작으면 최대 × 1.18)이 들어가게, 최소 ±1.
 * 한두 개의 극단값(예: 60세션 +1,246%p)이 나머지를 한 점으로 뭉개지 않게 한다 — 범위 밖 항목은 가장자리에 붙이고 ▶ 표지(값은 이름 줄·말풍선에 그대로).
 */
export function domainOf(items: readonly { x: number; y: number }[]): Dom {
  const half = (vs: number[]) => {
    if (!vs.length) return 1;
    const a = vs.map(Math.abs).sort((p, q) => p - q);
    const max = a[a.length - 1];
    const q90 = a[Math.min(a.length - 1, Math.floor(a.length * 0.9))];
    return Math.max(1, Math.min(max * 1.18, a.length >= 8 ? q90 * 1.6 : max * 1.18));
  };
  const hx = half(items.map((i) => i.x));
  const hy = half(items.map((i) => i.y));
  return { x0: -hx, x1: hx, y0: -hy, y1: hy };
}

function niceStep(raw: number): number {
  const p = Math.pow(10, Math.floor(Math.log10(raw)));
  const f = raw / p;
  return (f < 1.5 ? 1 : f < 3.5 ? 2 : f < 7.5 ? 5 : 10) * p;
}

export class FlowEngine {
  private ctx: CanvasRenderingContext2D;
  private W = 0;
  private H = 0;
  private DPR = 1;
  private P = { l: 0, t: 0, r: 0, b: 0, w: 0, h: 0 };
  private pal: Record<string, number[]> = {};
  private fonts = { sans: 'system-ui, sans-serif', mono: 'ui-monospace, monospace' };
  private dark = true;
  private cur: Layer | null = null;
  private old: Layer | null = null;
  private trans: Trans | null = null;
  private raf = 0;
  private reduced: () => boolean;
  sel: string | null = null;
  hov: string | null = null;
  /** 전환이 끝나거나 자리가 바뀔 때(덮개 단추 위치 갱신). */
  onSettle: (() => void) | null = null;

  constructor(
    private canvas: HTMLCanvasElement,
    private host: HTMLElement,
    reduced: () => boolean,
  ) {
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error('canvas 2d 없음');
    this.ctx = ctx;
    this.reduced = reduced;
  }

  destroy(): void {
    cancelAnimationFrame(this.raf);
    this.raf = 0;
  }

  get busy(): boolean {
    return this.trans !== null;
  }

  resize(w: number, h: number, dpr: number): void {
    this.W = Math.max(280, w);
    this.H = Math.max(260, h);
    this.DPR = Math.min(2, dpr || 1);
    this.canvas.width = Math.round(this.W * this.DPR);
    this.canvas.height = Math.round(this.H * this.DPR);
    const narrow = this.W < 620;
    this.P = { l: narrow ? 36 : 52, t: 14, r: this.W - (narrow ? 8 : 14), b: this.H - (narrow ? 28 : 32), w: 0, h: 0 };
    this.P.w = this.P.r - this.P.l;
    this.P.h = this.P.b - this.P.t;
    if (this.cur) this.layout(this.cur);
    this.draw();
  }

  private readPalette(): void {
    const s = getComputedStyle(this.host);
    const v = (n: string, fb: number[]) => rgbOf(s.getPropertyValue(n), fb);
    this.pal = {
      bg: v('--bg', [11, 11, 12]),
      ink: v('--ink', [236, 235, 231]),
      ink2: v('--ink2', [168, 166, 161]),
      ink3: v('--ink3', [127, 125, 120]),
      line: v('--line', [35, 35, 37]),
      line2: v('--line2', [49, 49, 52]),
      up: v('--up', [255, 84, 104]),
      down: v('--down', [74, 141, 255]),
      // 선·링 색(규약 ① --pt). 이름 글자는 잉크.
      accent: v('--pt', [217, 119, 87]),
    };
    this.fonts = {
      sans: s.getPropertyValue('--f-sans').trim() || 'system-ui, sans-serif',
      mono: s.getPropertyValue('--f-mono').trim() || 'ui-monospace, monospace',
    };
    const bg = this.pal.bg;
    this.dark = (bg[0] + bg[1] + bg[2]) / 3 < 100;
  }

  private X(L: Layer, v: number): number {
    return this.P.l + ((v - L.dom.x0) / (L.dom.x1 - L.dom.x0)) * this.P.w;
  }

  private Y(L: Layer, v: number): number {
    return this.P.t + ((L.dom.y1 - v) / (L.dom.y1 - L.dom.y0)) * this.P.h;
  }

  private radius(size: number | null, max: number): number {
    const rmax = this.W < 620 ? 30 : 44;
    if (size === null || !(size > 0) || !(max > 0)) return 5;
    return clamp(Math.sqrt(size / max) * rmax, 5, rmax);
  }

  private makeLayer(scene: Scene): Layer {
    const L: Layer = { scene, dom: scene.dom ?? domainOf(scene.items), axesA: 1, cam: null, nodes: [] };
    L.nodes = scene.items.map((it) => ({ it, x: 0, y: 0, r: 0, a: 1, ov: false, tx: 0, ty: 0, tr: 0, x0: 0, y0: 0, r0: 0, px: 0, py: 0, pr: 0, inten: 0, col: [0, 0, 0], cx: 0, cy: 0 }));
    this.layout(L);
    return L;
  }

  private layout(L: Layer): void {
    if (!this.pal.ink) this.readPalette();
    const max = Math.max(0, ...L.scene.items.map((i) => i.size ?? 0));
    const maxAbs = Math.max(0.8, ...L.scene.items.map((i) => (i.tone === null ? 0 : Math.abs(i.tone))));
    const maxDist = Math.max(1e-9, ...L.scene.items.map((i) => Math.hypot(i.x, i.y)));
    const lim = (v: number, lo: number, hi: number) => Math.max(lo + (hi - lo) * 0.015, Math.min(hi - (hi - lo) * 0.015, v));
    for (const n of L.nodes) {
      n.cx = n.it.x > L.dom.x1 ? 1 : n.it.x < L.dom.x0 ? -1 : 0;
      n.cy = n.it.y > L.dom.y1 ? 1 : n.it.y < L.dom.y0 ? -1 : 0;
      n.tx = this.X(L, lim(n.it.x, L.dom.x0, L.dom.x1));
      n.ty = this.Y(L, lim(n.it.y, L.dom.y0, L.dom.y1));
      n.tr = this.radius(n.it.size, max);
      if (n.it.quad !== undefined) {
        const q = n.it.quad;
        n.col = q === 'LEAD' ? this.pal.up : q === 'LAG' ? this.pal.down : this.pal.ink3;
        n.inten = q === 'LEAD' || q === 'LAG' ? Math.min(1, Math.hypot(n.it.x, n.it.y) / maxDist) : 0;
      } else {
        const t = n.it.tone;
        const flat = t === null || Math.abs(t) < 0.05;
        n.col = flat ? this.pal.ink3 : t > 0 ? this.pal.up : this.pal.down;
        n.inten = flat ? 0 : Math.min(1, Math.abs(t) / maxAbs);
      }
      if (!n.ov) {
        n.x = n.tx;
        n.y = n.ty;
        n.r = n.tr;
      }
    }
  }

  /** 단계 바꾸기 — how: in(들어가기, 부모 열쇠) · out(나오기, 돌아갈 원 열쇠) · morph(같은 단계 값 변화) · none. */
  setScene(scene: Scene, how: 'in' | 'out' | 'morph' | 'none', key: string | null = null): void {
    if (this.trans) this.endTrans();
    this.readPalette();
    // 단계가 바뀌면 옛 단계의 올림·선택 표시를 들고 가지 않는다(남으면 새 그림 전체가 흐려진다).
    if (scene.key !== this.cur?.scene.key) this.hov = null;
    const prev = this.cur;
    if (prev) prev.cam = null;
    const next = this.makeLayer(scene);
    this.cur = next;
    this.old = prev;
    if (!prev || how === 'none') {
      this.old = null;
      if (how === 'none' || this.reduced()) {
        this.draw();
        this.onSettle?.();
        return;
      }
      this.trans = this.packIn(null, null, next);
    } else if (this.reduced()) {
      this.trans = this.fade(prev, next);
    } else if (how === 'in') {
      this.trans = this.packIn(prev, key, next);
    } else if (how === 'out') {
      this.trans = this.packOut(prev, key, next);
    } else {
      this.trans = this.morph(prev, next);
    }
    this.kick();
  }

  /** 전환 끝내기(누르면 바로). */
  finish(): void {
    if (this.trans) this.endTrans();
  }

  private endTrans(): void {
    this.trans = null;
    this.old = null;
    if (this.cur) {
      this.cur.axesA = 1;
      this.cur.cam = null;
      for (const n of this.cur.nodes) {
        n.ov = false;
        n.a = 1;
      }
      this.layout(this.cur);
    }
    this.draw();
    this.onSettle?.();
  }

  private kick(): void {
    if (this.raf) return;
    const tick = (now: number) => {
      this.raf = 0;
      if (this.trans) {
        const done = this.trans.step(now);
        if (done) {
          this.endTrans();
          return;
        }
        this.draw();
        this.raf = requestAnimationFrame(tick);
      }
    };
    this.raf = requestAnimationFrame(tick);
  }

  redraw(): void {
    this.readPalette();
    if (this.cur && !this.trans) this.layout(this.cur);
    this.draw();
  }

  hit(x: number, y: number): string | null {
    if (!this.cur || this.trans) return null;
    const ns = [...this.cur.nodes].sort((a, b) => a.r - b.r);
    for (const n of ns) if (Math.hypot(n.x - x, n.y - y) <= n.r + 5) return n.it.key;
    return null;
  }

  posOf(key: string): { x: number; y: number; r: number } | null {
    const n = this.cur?.nodes.find((m) => m.it.key === key);
    return n && !this.trans ? { x: n.x, y: n.y, r: n.r } : null;
  }

  /** 원의 칠(멈춘 그림에서 그 원을 그리는 그대로 — 채움 · 테두리 1.25px). 지도 → 관계망 전환의 대역이 같은 모양으로 출발한다. */
  paintOf(key: string): { fill: string; stroke: string; line: number } | null {
    const n = this.cur?.nodes.find((m) => m.it.key === key);
    if (!n || this.trans) return null;
    const fa = (this.dark ? 0.2 : 0.16) + 0.5 * n.inten;
    return { fill: rgba(mix(this.pal.bg, n.col, fa), 1), stroke: rgba(n.col, 1), line: 1.25 };
  }

  // ── 전환 ──

  private snapshot(L: Layer): void {
    for (const n of L.nodes) {
      n.x0 = n.x;
      n.y0 = n.y;
      n.r0 = n.r;
    }
  }

  private origin(L: Layer): { x: number; y: number } {
    return { x: this.X(L, 0), y: this.Y(L, 0) };
  }

  private packFor(L: Layer, O: { x: number; y: number }, Rp: number): void {
    const max = Math.max(0, ...L.scene.items.map((i) => i.size ?? 0));
    const rs = L.nodes.map((n) => this.radius(n.it.size, max));
    const pk = packCircles(rs);
    const sc = (Rp * 0.84) / pk.R;
    L.nodes.forEach((n, i) => {
      n.px = O.x + pk.pos[i].x * sc;
      n.py = O.y + pk.pos[i].y * sc;
      n.pr = rs[i] * sc;
    });
  }

  private packLabels(L: Layer, alpha: number): void {
    if (alpha <= 0.02) return;
    const c = this.ctx;
    for (const n of L.nodes) {
      if (n.a < 0.3 || n.r < 16) continue;
      const a = alpha * n.a;
      c.textAlign = 'center';
      c.lineJoin = 'round';
      c.lineWidth = 3.5;
      c.strokeStyle = rgba(this.pal.bg, 0.9 * a);
      c.font = `600 13px ${this.fonts.sans}`;
      c.textBaseline = 'bottom';
      c.fillStyle = rgba(this.pal.ink, a);
      c.strokeText(n.it.name, n.x, n.y + 1);
      c.fillText(n.it.name, n.x, n.y + 1);
      if (n.it.packSub) {
        c.font = `500 11.5px ${this.fonts.mono}`;
        c.textBaseline = 'top';
        c.fillStyle = rgba(this.pal.ink2, a);
        c.strokeText(n.it.packSub, n.x, n.y + 3);
        c.fillText(n.it.packSub, n.x, n.y + 3);
      }
    }
  }

  private packIn(oldL: Layer | null, parentKey: string | null, newL: Layer): Trans {
    const O = this.origin(newL);
    const Rp = Math.min(this.P.w, this.P.h) * 0.32;
    const pN = oldL && parentKey ? (oldL.nodes.find((n) => n.it.key === parentKey) ?? null) : null;
    if (oldL) this.snapshot(oldL);
    const P0 = pN ? { x: pN.x0, y: pN.y0, r: Math.max(4, pN.r0) } : { x: O.x, y: O.y, r: Rp };
    const kEnd = Rp / P0.r;
    this.packFor(newL, O, Rp);
    const rank = new Map([...newL.nodes].sort((a, b) => (b.it.size ?? 0) - (a.it.size ?? 0)).map((n, i) => [n.it.key, i]));
    newL.axesA = 0;
    for (const n of newL.nodes) {
      n.ov = true;
      n.a = 0;
      n.x = n.px;
      n.y = n.py;
      n.r = n.pr;
    }
    const big: Big = { x: P0.x, y: P0.y, r: P0.r, col: pN ? pN.col : this.pal.ink3, inten: pN ? pN.inten : 0.3, a: oldL ? 1 : 0, fillMul: 1 };
    const T = oldL ? { zoom: 380, pack: 300, hold: 780, out: 440 } : { zoom: 0, pack: 260, hold: 760, out: 440 };
    const t0 = performance.now();
    let packA = 0;
    const tr: Trans = {
      big,
      labelsOK: false,
      overlay: () => this.packLabels(newL, packA),
      step: (now) => {
        const e = (now - t0) / SLOW;
        if (oldL) {
          const z = easeIO(e / T.zoom);
          const k = Math.exp(Math.log(kEnd) * z);
          const cx = lerp(P0.x, O.x, z);
          const cy = lerp(P0.y, O.y, z);
          oldL.cam = { k, tx: cx - k * P0.x, ty: cy - k * P0.y };
          oldL.axesA = 1 - easeCubic(e / (T.zoom * 0.75));
          for (const n of oldL.nodes) {
            n.ov = true;
            n.a = n === pN ? 0 : 1 - easeCubic(e / (T.zoom * 0.85));
          }
          big.x = cx;
          big.y = cy;
          big.r = P0.r * k;
        } else {
          big.a = easeCubic(e / 220);
        }
        big.fillMul = 1 - 0.7 * easeCubic((e - T.pack + 60) / 260);
        for (const n of newL.nodes) {
          const i = rank.get(n.it.key) ?? 0;
          const ap = easeCubic((e - T.pack - i * 40) / 220);
          const me = easeQuint((e - T.hold - i * 22) / T.out);
          n.x = lerp(n.px, n.tx, me);
          n.y = lerp(n.py, n.ty, me);
          n.r = lerp(n.pr * (0.7 + 0.3 * ap), n.tr, me);
          n.a = ap;
        }
        packA = clamp((e - T.pack - 120) / 160) * (1 - clamp((e - T.hold) / 140));
        const sh = easeIO((e - T.hold) / (T.out * 0.8));
        if (e > T.zoom) {
          big.x = O.x;
          big.y = O.y;
          big.r = Rp * (1 - sh);
        }
        if (sh > 0) big.a = (oldL ? 1 : easeCubic(e / 220)) * (1 - sh);
        newL.axesA = easeCubic((e - T.hold) / 360);
        tr.labelsOK = e > T.hold + T.out - 60;
        return e > T.hold + T.out + 120;
      },
    };
    return tr;
  }

  private packOut(innerL: Layer, parentKey: string | null, outerL: Layer): Trans {
    this.snapshot(innerL);
    const O = this.origin(innerL);
    const Rp = Math.min(this.P.w, this.P.h) * 0.32;
    const pN = parentKey ? (outerL.nodes.find((n) => n.it.key === parentKey) ?? null) : null;
    const Pt = pN ? { x: pN.tx, y: pN.ty, r: Math.max(4, pN.tr) } : { x: O.x, y: O.y, r: Rp };
    const kStart = Rp / Pt.r;
    this.packFor(innerL, O, Rp);
    const rank = new Map([...innerL.nodes].sort((a, b) => (b.it.size ?? 0) - (a.it.size ?? 0)).map((n, i) => [n.it.key, i]));
    outerL.axesA = 0;
    for (const n of outerL.nodes) {
      n.ov = true;
      n.a = 0;
    }
    const big: Big = { x: O.x, y: O.y, r: 0, col: pN ? pN.col : this.pal.ink3, inten: pN ? pN.inten : 0.3, a: 0, fillMul: 0.3 };
    // 나오기(packOut) = 시안 MotionMap: 고리 들어옴 440 → 풀기(묶음으로 접힘) 300 → 줌 아웃 380ms.
    const T = { ring: 440, pack: 440, unpack: 300, hold: 740, zoom: 380 };
    const t0 = performance.now();
    let packA = 0;
    const tr: Trans = {
      big,
      labelsOK: false,
      oldOnTop: true,
      overlay: () => this.packLabels(innerL, packA),
      step: (now) => {
        const e = (now - t0) / SLOW;
        innerL.axesA = 1 - easeCubic((e - 80) / 300);
        const gr = easeIO(e / T.ring);
        big.r = Rp * gr;
        big.a = gr;
        const z = easeIO((e - T.hold) / T.zoom);
        const k = Math.exp(Math.log(kStart) * (1 - z));
        const cx = lerp(O.x, Pt.x, z);
        const cy = lerp(O.y, Pt.y, z);
        if (e > T.hold) {
          big.x = cx;
          big.y = cy;
          big.r = Pt.r * k;
          big.fillMul = 0.3 + 0.7 * z;
        }
        const fold = e > T.hold ? big.r / Rp : 1;
        for (const n of innerL.nodes) {
          const i = rank.get(n.it.key) ?? 0;
          const m = easeIO((e - T.pack - Math.min(i, 8) * 12) / (T.unpack - 96));
          n.ov = true;
          const px = lerp(n.x0, n.px, m);
          const py = lerp(n.y0, n.py, m);
          const pr = lerp(n.r0, n.pr, m);
          n.x = big.x + (px - O.x) * fold;
          n.y = big.y + (py - O.y) * fold;
          n.r = pr * fold;
          n.a = 1 - easeCubic((e - T.hold) / 240);
        }
        packA = clamp((e - T.pack - T.unpack + 140) / 140) * (1 - clamp((e - T.hold) / 120));
        outerL.cam = e > T.hold ? { k, tx: cx - k * Pt.x, ty: cy - k * Pt.y } : { k: kStart, tx: O.x - kStart * Pt.x, ty: O.y - kStart * Pt.y };
        outerL.axesA = easeCubic((e - T.hold) / 360);
        for (const n of outerL.nodes) {
          if (n === pN) n.a = e > T.hold + T.zoom ? 1 : 0;
          else n.a = easeCubic((e - T.hold - 60) / 340);
        }
        if (e > T.hold + T.zoom) big.a = 0;
        tr.labelsOK = e > T.hold + T.zoom - 80;
        return e > T.hold + T.zoom + 140;
      },
    };
    return tr;
  }

  private morph(oldL: Layer, newL: Layer): Trans {
    this.snapshot(oldL);
    const prev = new Map(oldL.nodes.map((n) => [n.it.key, n]));
    for (const n of newL.nodes) {
      n.ov = true;
      const p = prev.get(n.it.key);
      n.x0 = p ? p.x0 : n.tx;
      n.y0 = p ? p.y0 : n.ty;
      n.r0 = p ? p.r0 : 0;
    }
    const keep = new Set(newL.nodes.map((n) => n.it.key));
    const t0 = performance.now();
    const tr: Trans = {
      big: null,
      labelsOK: false,
      step: (now) => {
        const e = now - t0;
        const a = easeQuint(e / 620);
        oldL.axesA = 1 - easeCubic(e / 260);
        for (const n of oldL.nodes) {
          n.ov = true;
          n.a = keep.has(n.it.key) ? 0 : 1 - easeCubic(e / 260);
        }
        newL.axesA = easeCubic((e - 80) / 320);
        for (const n of newL.nodes) {
          n.x = lerp(n.x0, n.tx, a);
          n.y = lerp(n.y0, n.ty, a);
          n.r = lerp(n.r0, n.tr, a);
          n.a = n.r0 ? 1 : easeCubic(e / 400);
        }
        tr.labelsOK = e > 300;
        return e > 700;
      },
    };
    return tr;
  }

  private fade(oldL: Layer, newL: Layer): Trans {
    const t0 = performance.now();
    return {
      big: null,
      labelsOK: true,
      step: (now) => {
        const f = clamp((now - t0) / 160);
        oldL.axesA = 1 - f;
        for (const n of oldL.nodes) {
          n.ov = true;
          n.a = 1 - f;
        }
        newL.axesA = f;
        for (const n of newL.nodes) n.a = f;
        return f >= 1;
      },
    };
  }

  // ── 그리기 ──

  private withCam(L: Layer, fn: () => void): void {
    if (!L.cam) {
      fn();
      return;
    }
    const c = this.ctx;
    c.save();
    c.setTransform(this.DPR * L.cam.k, 0, 0, this.DPR * L.cam.k, this.DPR * L.cam.tx, this.DPR * L.cam.ty);
    fn();
    c.restore();
  }

  draw(): void {
    const c = this.ctx;
    if (!this.pal.ink) this.readPalette();
    c.setTransform(this.DPR, 0, 0, this.DPR, 0, 0);
    c.clearRect(0, 0, this.W, this.H);
    const P = this.P;
    c.save();
    c.beginPath();
    c.rect(0, 0, this.W, P.b + 40);
    c.clip();
    if (this.old) this.withCam(this.old, () => this.drawAxes(this.old as Layer));
    if (this.cur) this.withCam(this.cur, () => this.drawAxes(this.cur as Layer));
    c.restore();
    c.save();
    c.beginPath();
    c.rect(P.l - 1, P.t - 1, P.w + 2, P.h + 2);
    c.clip();
    const tr = this.trans;
    if (this.old && !tr?.oldOnTop) this.withCam(this.old, () => this.drawBubbles(this.old as Layer));
    if (tr?.big) this.drawBig(tr.big);
    if (this.cur && !tr) this.drawTails(this.cur);
    if (this.cur) this.withCam(this.cur, () => this.drawBubbles(this.cur as Layer));
    if (this.old && tr?.oldOnTop) this.withCam(this.old, () => this.drawBubbles(this.old as Layer));
    tr?.overlay?.();
    c.restore();
    if (this.cur && (!tr || tr.labelsOK)) this.drawLabels(this.cur);
    if (this.cur && !tr) this.drawCrosshair(this.cur);
  }

  private drawAxes(L: Layer): void {
    const a = L.axesA;
    if (a <= 0.01) return;
    const c = this.ctx;
    const P = this.P;
    const pal = this.pal;
    const cx = this.X(L, 0);
    const cy = this.Y(L, 0);
    c.save();
    c.globalAlpha = a;
    const ta = 0.045;
    c.fillStyle = rgba(pal.up, ta);
    c.fillRect(cx, P.t, P.r - cx, cy - P.t);
    c.fillStyle = rgba(pal.down, ta);
    c.fillRect(P.l, cy, cx - P.l, P.b - cy);
    c.strokeStyle = rgba(pal.line, 1);
    c.lineWidth = 1;
    c.font = `500 11px ${this.fonts.mono}`;
    c.fillStyle = rgba(pal.ink3, 1);
    const base = L.scene.axisBase ?? 0;
    const tick = (v: number) =>
      base !== 0
        ? (base + v).toLocaleString('ko-KR', { maximumFractionDigits: 2 })
        : Math.abs(v) < 1e-9
          ? '0'
          : `${v > 0 ? '+' : '−'}${Math.abs(v).toLocaleString('ko-KR', { maximumFractionDigits: 1 })}`;
    const xs = niceStep((L.dom.x1 - L.dom.x0) / 7);
    c.textAlign = 'center';
    c.textBaseline = 'top';
    for (let v = Math.ceil(L.dom.x0 / xs) * xs; v <= L.dom.x1 + 1e-9; v += xs) {
      const x = Math.round(this.X(L, v)) + 0.5;
      if (Math.abs(v) > 1e-9) {
        c.beginPath();
        c.moveTo(x, P.t);
        c.lineTo(x, P.b);
        c.stroke();
      }
      c.fillText(tick(v), x, P.b + 8);
    }
    const ys = niceStep((L.dom.y1 - L.dom.y0) / 6);
    c.textAlign = 'right';
    c.textBaseline = 'middle';
    for (let v = Math.ceil(L.dom.y0 / ys) * ys; v <= L.dom.y1 + 1e-9; v += ys) {
      const y = Math.round(this.Y(L, v)) + 0.5;
      if (Math.abs(v) > 1e-9) {
        c.beginPath();
        c.moveTo(P.l, y);
        c.lineTo(P.r, y);
        c.stroke();
      }
      c.fillText(tick(v), P.l - 8, y);
    }
    c.strokeStyle = rgba(pal.line2, 1);
    c.beginPath();
    c.moveTo(Math.round(cx) + 0.5, P.t);
    c.lineTo(Math.round(cx) + 0.5, P.b);
    c.moveTo(P.l, Math.round(cy) + 0.5);
    c.lineTo(P.r, Math.round(cy) + 0.5);
    c.stroke();
    // 사분면 이름 + 뜻 한 줄(부호 정의)
    const narrow = this.W < 620;
    const qa = this.dark ? 0.5 : 0.58;
    const pad = 16;
    const q = L.scene.quads;
    const quad = (t: [string, string], col: number[], right: boolean, top: boolean) => {
      const x = right ? P.r - pad : P.l + pad;
      c.textAlign = right ? 'right' : 'left';
      c.font = `650 ${narrow ? 16 : 20}px ${this.fonts.sans}`;
      c.fillStyle = rgba(col, qa);
      if (top) {
        c.textBaseline = 'top';
        c.fillText(t[0], x, P.t + pad - 4);
      } else {
        c.textBaseline = 'bottom';
        c.fillText(t[0], x, P.b - pad - (narrow || !t[1] ? 0 : 17));
      }
      if (narrow || !t[1]) return;
      c.font = `500 12px ${this.fonts.sans}`;
      c.fillStyle = rgba(pal.ink3, 1);
      if (top) {
        c.textBaseline = 'top';
        c.fillText(t[1], x, P.t + pad + 22);
      } else {
        c.textBaseline = 'bottom';
        c.fillText(t[1], x, P.b - pad);
      }
    };
    quad(q.lead, pal.up, true, true);
    quad(q.weak, pal.ink3, true, false);
    quad(q.lag, pal.down, false, false);
    quad(q.impr, pal.ink3, false, true);
    const halo = (txt: string, x: number, y: number) => {
      c.lineWidth = 4;
      c.lineJoin = 'round';
      c.strokeStyle = rgba(pal.bg, 0.9);
      c.strokeText(txt, x, y);
      c.fillText(txt, x, y);
    };
    c.font = `600 12px ${this.fonts.sans}`;
    c.fillStyle = rgba(pal.ink2, 1);
    c.textBaseline = 'bottom';
    c.textAlign = 'right';
    halo(`${L.scene.axisNames.x} 강함 →`, P.r - 8, cy - 6);
    c.textAlign = 'left';
    halo(`← ${L.scene.axisNames.x} 약함`, P.l + 8, cy - 6);
    c.textBaseline = 'top';
    halo(`↑ ${L.scene.axisNames.y} 강함`, cx + 8, P.t + 6);
    c.textBaseline = 'bottom';
    halo(`↓ ${L.scene.axisNames.y} 약함`, cx + 8, P.b - 6);
    c.font = `500 11.5px ${this.fonts.sans}`;
    c.fillStyle = rgba(pal.ink3, 1);
    c.textBaseline = 'top';
    halo(`가운데 십자 = 기준 ${L.scene.parentName}`, cx + 8, cy + 8);
    c.restore();
  }

  private drawBig(d: Big): void {
    if (d.a <= 0.01) return;
    const c = this.ctx;
    const fa = ((this.dark ? 0.2 : 0.16) + 0.5 * d.inten) * d.fillMul;
    c.beginPath();
    c.arc(d.x, d.y, Math.max(0, d.r), 0, Math.PI * 2);
    c.fillStyle = rgba(mix(this.pal.bg, d.col, fa), d.a);
    c.fill();
    c.lineWidth = 1.25;
    c.strokeStyle = rgba(d.col, d.a);
    c.stroke();
  }

  /** 꼬리 — 지나온 자리를 옅은 선(머리 쪽이 진하고 굵게)으로, 5세션마다 작은 마디. 값 없는 세션에서 끊는다. */
  private drawTails(L: Layer): void {
    const c = this.ctx;
    const focus = this.hov ?? this.sel;
    const lim = (v: number, lo: number, hi: number) => Math.max(lo + (hi - lo) * 0.015, Math.min(hi - (hi - lo) * 0.015, v));
    c.save();
    c.lineCap = 'round';
    for (const n of L.nodes) {
      const tail = n.it.tail;
      if (!tail || tail.length < 1 || n.a <= 0.01) continue;
      const isF = n.it.key === focus;
      const dim = focus && !isF ? 0.32 : 1;
      const col = isF ? n.col : this.pal.ink3;
      const pts = [
        ...tail.map((p) => (p ? { x: this.X(L, lim(p.x, L.dom.x0, L.dom.x1)), y: this.Y(L, lim(p.y, L.dom.y0, L.dom.y1)) } : null)),
        { x: n.x, y: n.y },
      ];
      const m = pts.length - 1;
      for (let j = 1; j <= m; j++) {
        const a = pts[j - 1];
        const b = pts[j];
        if (!a || !b) continue;
        const f = j / m;
        c.strokeStyle = rgba(col, (0.08 + 0.62 * f * f) * n.a * dim);
        c.lineWidth = 0.8 + (isF ? 2.6 : 1.8) * f;
        c.beginPath();
        c.moveTo(a.x, a.y);
        c.lineTo(b.x, b.y);
        c.stroke();
      }
      c.fillStyle = rgba(this.pal.bg, n.a * dim);
      c.strokeStyle = rgba(col, 0.75 * n.a * dim);
      c.lineWidth = 1;
      for (let back = 5; back < m; back += 5) {
        const q = pts[m - back];
        if (!q) continue;
        c.beginPath();
        c.arc(q.x, q.y, isF ? 2.6 : 2, 0, Math.PI * 2);
        c.fill();
        c.stroke();
      }
    }
    c.restore();
  }

  private drawBubbles(L: Layer): void {
    const c = this.ctx;
    const pal = this.pal;
    const focus = this.hov ?? this.sel;
    const steady = !this.trans;
    const ns = [...L.nodes].sort((a, b) => b.r - a.r);
    for (const n of ns) {
      if (n.a <= 0.01 || n.r <= 0.2) continue;
      const dim = steady && L === this.cur && focus && n.it.key !== focus ? 0.55 : 1;
      const fa = (this.dark ? 0.2 : 0.16) + 0.5 * n.inten;
      c.beginPath();
      c.arc(n.x, n.y, n.r, 0, Math.PI * 2);
      c.fillStyle = rgba(mix(pal.bg, n.col, fa), n.a * (dim < 1 ? 0.75 : 1));
      c.fill();
      c.lineWidth = 1.25;
      c.strokeStyle = rgba(n.col, n.a * dim);
      c.stroke();
      if (L !== this.cur) continue;
      if ((n.cx || n.cy) && n.a > 0.5) {
        // 범위 밖 — 바깥 방향 작은 삼각형
        const ang = Math.atan2(-n.cy, n.cx);
        const d = n.r + 9;
        const hx = n.x + d * Math.cos(ang);
        const hy = n.y + d * Math.sin(ang);
        c.beginPath();
        c.moveTo(hx + 5 * Math.cos(ang), hy + 5 * Math.sin(ang));
        c.lineTo(hx + 5 * Math.cos(ang + 2.3), hy + 5 * Math.sin(ang + 2.3));
        c.lineTo(hx + 5 * Math.cos(ang - 2.3), hy + 5 * Math.sin(ang - 2.3));
        c.closePath();
        c.fillStyle = rgba(pal.ink2, n.a * dim);
        c.fill();
      }
      if (n.it.bot && n.r > 4) {
        c.save();
        c.setLineDash([2, 3]);
        c.beginPath();
        c.arc(n.x, n.y, n.r + 3.5, 0, Math.PI * 2);
        c.lineWidth = 1.2;
        c.strokeStyle = rgba(pal.ink, 0.75 * n.a * dim);
        c.stroke();
        c.restore();
      }
      if (n.it.spans > 0 && n.r > 4) {
        c.fillStyle = rgba(pal.ink, 0.8 * n.a * dim);
        for (let m = 0; m < n.it.spans; m++) {
          const ang = -Math.PI / 3 + m * 0.42;
          const rr = n.r + 4.2;
          c.beginPath();
          c.arc(n.x + rr * Math.cos(ang), n.y + rr * Math.sin(ang), 2.3, 0, Math.PI * 2);
          c.fill();
        }
      }
      if (n.it.key === this.sel) {
        c.beginPath();
        c.arc(n.x, n.y, n.r + 6, 0, Math.PI * 2);
        c.lineWidth = 2;
        c.strokeStyle = rgba(pal.accent, n.a);
        c.stroke();
      } else if (n.it.key === this.hov) {
        c.beginPath();
        c.arc(n.x, n.y, n.r + 5, 0, Math.PI * 2);
        c.lineWidth = 1;
        c.strokeStyle = rgba(pal.ink, 0.7 * n.a);
        c.stroke();
      }
    }
  }

  private drawLabels(L: Layer): void {
    const c = this.ctx;
    const P = this.P;
    const ns = L.nodes.filter((n) => n.a > 0.05);
    if (!ns.length) return;
    const focus = this.hov ?? this.sel;
    const pri = [...ns].sort((a, b) => Number(b.it.key === this.sel) - Number(a.it.key === this.sel) || Number(b.it.key === this.hov) - Number(a.it.key === this.hov) || (b.it.size ?? 0) - (a.it.size ?? 0));
    // 사분면 이름·뜻 자리는 미리 차지(이름표가 그 위에 겹치지 않게).
    const qw = this.W < 620 ? 70 : 230;
    const qh = this.W < 620 ? 22 : 42;
    const placed: number[][] = [
      [P.r - 16 - qw, P.t + 8, qw, qh],
      [P.r - 16 - qw, P.b - 12 - qh, qw, qh],
      [P.l + 16, P.b - 12 - qh, qw, qh],
      [P.l + 16, P.t + 8, qw, qh],
    ];
    const hitsBubble = (rx: number, ry: number, rw: number, rh: number, self: Node) =>
      ns.some((o) => {
        if (o === self) return false;
        const nx = clamp(o.x, rx, rx + rw);
        const ny = clamp(o.y, ry, ry + rh);
        return Math.hypot(o.x - nx, o.y - ny) < o.r + 1;
      });
    const limit = this.W < 620 ? 8 : 16;
    let count = 0;
    const nameFont = `600 13px ${this.fonts.sans}`;
    const subFont = `500 11.5px ${this.fonts.mono}`;
    for (const n of pri) {
      const must = n.it.key === this.sel || n.it.key === this.hov;
      if (!must && count >= limit) continue;
      c.font = nameFont;
      const nw = c.measureText(n.it.name).width;
      c.font = subFont;
      const vw = c.measureText(n.it.sub).width;
      const w = Math.max(nw, vw) + 2;
      const h = 32;
      const g = n.r + 7;
      const cands = [
        [g, -h / 2],
        [-g - w, -h / 2],
        [-w / 2, -g - h],
        [-w / 2, g],
        [g * 0.72, -g * 0.72 - h],
        [-g * 0.72 - w, -g * 0.72 - h],
        [g * 0.72, g * 0.72],
        [-g * 0.72 - w, g * 0.72],
      ];
      let pos: number[] | null = null;
      for (const [dx, dy] of cands) {
        const rx = n.x + dx;
        const ry = n.y + dy;
        if (rx < P.l + 2 || rx + w > P.r - 2 || ry < P.t + 2 || ry + h > P.b - 2) continue;
        if (placed.some((p) => rx < p[0] + p[2] + 4 && rx + w + 4 > p[0] && ry < p[1] + p[3] + 2 && ry + h + 2 > p[1])) continue;
        if (hitsBubble(rx, ry, w, h, n)) continue;
        pos = [rx, ry];
        break;
      }
      if (!pos) {
        if (!must) continue;
        pos = [n.x + g, n.y - h / 2];
      }
      placed.push([pos[0], pos[1], w, h]);
      count++;
      const dim = focus && n.it.key !== focus ? 0.55 : 1;
      const al = clamp(n.a) * dim;
      const left = pos[0] + w < n.x;
      const ax = left ? pos[0] + w : pos[0];
      c.textAlign = left ? 'right' : 'left';
      c.textBaseline = 'top';
      c.lineJoin = 'round';
      c.lineWidth = 3.5;
      c.strokeStyle = rgba(this.pal.bg, 0.9 * al);
      c.font = nameFont;
      c.strokeText(n.it.name, ax, pos[1]);
      c.fillStyle = rgba(this.pal.ink, al);
      c.fillText(n.it.name, ax, pos[1]);
      c.font = subFont;
      c.strokeText(n.it.sub, ax, pos[1] + 17);
      const t = n.it.tone;
      c.fillStyle = rgba(t === null || Math.abs(t) < 0.05 ? this.pal.ink3 : t > 0 ? this.pal.up : this.pal.down, al);
      c.fillText(n.it.sub, ax, pos[1] + 17);
    }
  }

  private drawCrosshair(L: Layer): void {
    const n = L.nodes.find((m) => m.it.key === this.hov);
    if (!n) return;
    const c = this.ctx;
    const P = this.P;
    c.save();
    c.setLineDash([3, 4]);
    c.strokeStyle = rgba(this.pal.ink3, 0.8);
    c.lineWidth = 1;
    c.beginPath();
    c.moveTo(n.x, n.y + n.r);
    c.lineTo(n.x, P.b);
    c.moveTo(n.x - n.r, n.y);
    c.lineTo(P.l, n.y);
    c.stroke();
    c.setLineDash([]);
    const pill = (txt: string, x: number, y: number, center: boolean) => {
      c.font = `500 11.5px ${this.fonts.mono}`;
      const w = c.measureText(txt).width + 12;
      const h = 19;
      const rx = center ? x - w / 2 : x - w;
      c.fillStyle = rgba(this.pal.ink, 1);
      c.beginPath();
      c.roundRect(rx, y - h / 2, w, h, 4);
      c.fill();
      c.fillStyle = rgba(this.pal.bg, 1);
      c.textAlign = 'center';
      c.textBaseline = 'middle';
      c.fillText(txt, rx + w / 2, y + 0.5);
    };
    const base = L.scene.axisBase ?? 0;
    const fmt = (v: number) => (base !== 0 ? (base + v).toFixed(2) : `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(2)}`);
    pill(fmt(n.it.x), n.x, P.b + 14, true);
    pill(fmt(n.it.y), P.l - 4, n.y, false);
    c.restore();
  }
}
