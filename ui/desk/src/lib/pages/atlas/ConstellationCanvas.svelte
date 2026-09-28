<script lang="ts">
  /**
   * 관계망 그래프 캔버스(plan/UI.md §21.2) — Canvas 2D. 섹터 블록(국장 묶음 · 미장 묶음) → 분야 원 → 종목 원(크기 = 시총,
   * 색 = 고른 상대강도 %p 5단 — 서버 값). 가까이 가면 로고(없으면 모노그램)·이름, 멀리서는 섹터·분야 이름만(의미 줌).
   * 선 = 서버가 준 관계뿐: 대응 분야(점선 곡선) · 동일 발행사·연계(실선) · 다른 섹터 걸침(선택·켬 때 점선).
   *
   * 조작: PC 휠 = 커서 기준 확대 · 끌기 = 이동 · 클릭 = 선택 · 더블클릭(종목) = 종목분석. 폰 = 두 손가락 핀치(확대 + 이동) ·
   * 한 손가락을 가로로 끌기 시작하면 이동(세로로 시작하면 페이지 스크롤) · 탭 = 선택 · 두 번 탭 = 확대 · 길게 눌러도 메뉴 없음.
   * **선택은 카메라를 옮기지 않는다** — `fit*` 는 부모의 명시적 동작(전체 · 그림에서 보기 · 검색)만 부른다.
   * 그리기는 바뀔 때만(requestAnimationFrame 한 번) — 멈춰 있으면 프레임을 쓰지 않는다.
   */
  import { onMount } from 'svelte';
  import { tone } from './graph';
  import {
    blockAt,
    fieldAt,
    fitBox,
    Grid,
    lit as litOf,
    monogram,
    nodeValue,
    selectionBox,
    TONE_ALPHA,
    WINDOW_INDEX,
    zoomAt,
    type Camera,
    type ColorBasis,
    type Selection,
    type World,
  } from './constellation';
  import { dropQueued, logoFor, onLogoReady } from './logos';
  import { pctText } from './graph';

  let {
    world,
    window,
    basis,
    selection,
    showSpans,
    height,
    label,
    fitKey,
    onselect,
    onopen,
  }: {
    world: World;
    window: number;
    basis: ColorBasis;
    selection: Selection;
    showSpans: boolean;
    height: number;
    label: string;
    /** 바뀌면 전체 보기로(시장 범위를 바꿨을 때) — 데이터가 새로 와도 카메라는 그대로. */
    fitKey: string;
    onselect: (sel: Selection) => void;
    onopen: (node: number) => void;
  } = $props();

  let wrap: HTMLDivElement;
  let canvas: HTMLCanvasElement;
  let width = $state(1);
  let dpr = 1;
  let cam: Camera = { k: 1, tx: 0, ty: 0 };
  let minK = 0.01;
  const MAX_K = 420;
  let raf = 0;
  let fitted = false;
  let lastDraw = $state(0);
  let hover = $state<{ index: number; x: number; y: number } | null>(null);

  const LOGO_PX = 9;
  const LABEL_PX = 18;
  const LABEL_BUDGET = 220;
  const FIELD_LABEL_PX = 34;

  const grid = $derived(new Grid(world));
  const hl = $derived(litOf(world, selection));

  function colors() {
    const s = getComputedStyle(wrap);
    const v = (name: string, fallback: string) => s.getPropertyValue(name).trim() || fallback;
    return {
      ink: v('--ink', '#ecebe7'),
      ink2: v('--ink2', '#a8a6a1'),
      ink3: v('--ink3', '#7f7d78'),
      line: v('--line', '#232325'),
      line2: v('--line2', '#313134'),
      s2: v('--s2', '#19191b'),
      bg: v('--bg', '#0b0b0c'),
      up: v('--up', '#ff5468'),
      down: v('--down', '#4a8dff'),
      accent: v('--accent', '#b69cff'),
      font: v('--f-sans', 'system-ui, sans-serif'),
    };
  }

  // ── 카메라(부모가 부르는 명시적 동작) ──
  export function fitAll(): void {
    cam = fitBox(world.bounds, width, height);
    minK = cam.k * 0.5;
    schedule();
  }

  export function fitSelection(sel: Selection): void {
    const box = selectionBox(world, sel);
    if (!box) return;
    const pad = Math.max(box[2] - box[0], box[3] - box[1]) * 0.35;
    cam = fitBox([box[0] - pad, box[1] - pad, box[2] + pad, box[3] + pad], width, height, MAX_K);
    schedule();
  }

  export function zoomBy(factor: number): void {
    cam = zoomAt(cam, width / 2, height / 2, factor, minK, MAX_K);
    schedule();
  }

  function schedule(): void {
    if (raf) return;
    raf = requestAnimationFrame(() => {
      raf = 0;
      draw();
    });
  }

  function toneColor(c: ReturnType<typeof colors>, value: number | null): { fill: string; alpha: number } | null {
    const t = tone(value);
    if (t === 'none') return null;
    return { fill: t.startsWith('up') ? c.up : c.down, alpha: TONE_ALPHA[t] };
  }

  function draw(): void {
    if (!canvas) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    const started = performance.now();
    const c = colors();
    const { k, tx, ty } = cam;
    const w = WINDOW_INDEX[window] ?? 0;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, width, height);
    const vx0 = -tx / k;
    const vy0 = -ty / k;
    const vx1 = (width - tx) / k;
    const vy1 = (height - ty) / k;
    const inView = (x: number, y: number, r: number) => x + r >= vx0 && x - r <= vx1 && y + r >= vy0 && y - r <= vy1;
    const L = hl;
    const S = (x: number) => x * k;

    // 섹터 블록 이름 · 묶음 이름(상자 없이 글자만 — 박스 금지 규칙).
    ctx.textBaseline = 'top';
    const blockLabels: [number, number, number, number][] = [];
    world.blocks.forEach((b, i) => {
      if (!inView(b.x + b.w / 2, b.y + b.h / 2, Math.max(b.w, b.h))) return;
      const dim = L !== null && L.blocks.size > 0 && !L.blocks.has(i) && !world.fields.some((f, fi) => f.block === i && L.fields.has(fi));
      ctx.globalAlpha = dim ? 0.35 : 1;
      const size = Math.max(11, Math.min(18, S(2.2)));
      ctx.font = `600 ${size}px ${c.font}`;
      const bx = b.x * k + tx;
      const by = b.y * k + ty;
      const box: [number, number, number, number] = [bx, by, bx + ctx.measureText(b.name).width, by + size];
      // 멀리서 옆 블록 이름과 겹치면 그 이름은 싣지 않는다(섹터 띠에 전부 있다).
      if (blockLabels.some((q) => !(box[2] < q[0] || box[0] > q[2] || box[3] < q[1] || box[1] > q[3]))) return;
      blockLabels.push(box);
      ctx.fillStyle = c.ink;
      ctx.fillText(b.name, bx, by);
    });
    ctx.globalAlpha = 1;
    for (const cl of world.clusters) {
      if (!inView(cl.x, cl.y, cl.r)) continue;
      const sr = S(cl.r);
      ctx.strokeStyle = c.line;
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.arc(cl.x * k + tx, cl.y * k + ty, sr, 0, Math.PI * 2);
      ctx.stroke();
      if (sr > 38) {
        ctx.font = `${Math.min(13, Math.max(10, sr / 12))}px ${c.font}`;
        ctx.fillStyle = c.ink3;
        ctx.textBaseline = 'bottom';
        ctx.fillText(cl.market === 'KR' ? '국장' : '미장', (cl.x - cl.r) * k + tx, (cl.y - cl.r) * k + ty + sr * 0.18);
      }
    }

    // 분야 원: 옅은 채움 = 분야 vs 섹터(고른 창).
    world.fields.forEach((f, i) => {
      if (!inView(f.x, f.y, f.r)) return;
      const sr = S(f.r);
      if (sr < 1) return;
      const doc = world.docs[f.market];
      const g = doc?.fields[f.index]?.rs.find((r) => r.window === window);
      const t = toneColor(c, g?.vs_sector_pct ?? null);
      const dim = L !== null && !L.fields.has(i);
      ctx.globalAlpha = dim ? 0.25 : 1;
      ctx.beginPath();
      ctx.arc(f.x * k + tx, f.y * k + ty, sr, 0, Math.PI * 2);
      if (t) {
        ctx.globalAlpha = (dim ? 0.25 : 1) * t.alpha * 0.16;
        ctx.fillStyle = t.fill;
        ctx.fill();
        ctx.globalAlpha = dim ? 0.25 : 1;
      }
      ctx.strokeStyle = L?.fields.has(i) ? c.ink2 : c.line2;
      ctx.lineWidth = L?.fields.has(i) ? 1.4 : 1;
      ctx.stroke();
    });
    ctx.globalAlpha = 1;

    // 대응 분야(국장↔미장, 점선 곡선).
    ctx.setLineDash([5, 4]);
    world.fieldEdges.forEach((e, i) => {
      const a = world.fields[e.a];
      const b = world.fields[e.b];
      const on = L?.fieldEdges.has(i) ?? false;
      if (L !== null && !on) return;
      const ax = a.x * k + tx;
      const ay = a.y * k + ty;
      const bx = b.x * k + tx;
      const by = b.y * k + ty;
      if (Math.max(ax, bx) < 0 || Math.min(ax, bx) > width || Math.max(ay, by) < 0 || Math.min(ay, by) > height) return;
      ctx.strokeStyle = on ? c.ink : c.ink3;
      ctx.globalAlpha = on ? 0.9 : 0.22;
      ctx.lineWidth = on ? 1.4 : 1;
      ctx.beginPath();
      ctx.moveTo(ax, ay);
      const d = Math.hypot(bx - ax, by - ay);
      ctx.quadraticCurveTo((ax + bx) / 2, (ay + by) / 2 - Math.min(90, d * 0.22), bx, by);
      ctx.stroke();
    });
    ctx.setLineDash([]);
    ctx.globalAlpha = 1;

    // 종목 원 — 톤별로 모아 한 번에 칠한다(수천 개).
    const drawNodes = (pass: 'dim' | 'lit' | 'all') => {
      const buckets = new Map<string, number[]>();
      const big: number[] = [];
      for (let i = 0; i < world.nodes.length; i++) {
        const n = world.nodes[i];
        if (pass !== 'all' && L !== null && (L.nodes.has(i) ? pass === 'dim' : pass === 'lit')) continue;
        if (!inView(n.x, n.y, n.r)) continue;
        const sr = S(n.r);
        if (sr >= LOGO_PX) {
          big.push(i);
          continue;
        }
        const t = tone(nodeValue(n.row, window, basis));
        const list = buckets.get(t);
        if (list) list.push(i);
        else buckets.set(t, [i]);
      }
      const base = pass === 'dim' ? 0.14 : 1;
      for (const [t, list] of buckets) {
        ctx.beginPath();
        for (const i of list) {
          const n = world.nodes[i];
          const sx = n.x * k + tx;
          const sy = n.y * k + ty;
          const sr = Math.max(S(n.r), 0.7);
          ctx.moveTo(sx + sr, sy);
          ctx.arc(sx, sy, sr, 0, Math.PI * 2);
        }
        if (t === 'none') {
          ctx.globalAlpha = base * 0.55;
          ctx.fillStyle = c.line2;
          ctx.fill();
        } else {
          ctx.globalAlpha = base * TONE_ALPHA[t as keyof typeof TONE_ALPHA];
          ctx.fillStyle = t.startsWith('up') ? c.up : c.down;
          ctx.fill();
        }
      }
      ctx.globalAlpha = base;
      const wanted = new Set<string>();
      for (const i of big) {
        const n = world.nodes[i];
        const sx = n.x * k + tx;
        const sy = n.y * k + ty;
        const sr = S(n.r);
        const t = toneColor(c, nodeValue(n.row, window, basis));
        ctx.beginPath();
        ctx.arc(sx, sy, sr, 0, Math.PI * 2);
        ctx.fillStyle = c.s2;
        ctx.fill();
        const ring = Math.max(1.5, sr * 0.14);
        const inner = sr - ring;
        const bitmap = n.row.logo ? logoFor(n.market, n.row.code) : null;
        if (n.row.logo) wanted.add(`${n.market}:${n.row.code}`);
        if (bitmap) {
          ctx.save();
          ctx.beginPath();
          ctx.arc(sx, sy, inner, 0, Math.PI * 2);
          ctx.clip();
          ctx.drawImage(bitmap, sx - inner, sy - inner, inner * 2, inner * 2);
          ctx.restore();
        } else {
          const text = monogram(n.market, n.row);
          ctx.fillStyle = c.ink2;
          ctx.font = `600 ${Math.max(8, inner * (text.length > 1 ? 0.78 : 1.0))}px ${c.font}`;
          ctx.textAlign = 'center';
          ctx.textBaseline = 'middle';
          ctx.fillText(text, sx, sy + 0.5);
          ctx.textAlign = 'start';
        }
        ctx.beginPath();
        ctx.arc(sx, sy, sr - ring / 2, 0, Math.PI * 2);
        ctx.lineWidth = ring;
        if (t) {
          ctx.strokeStyle = t.fill;
          ctx.globalAlpha = base * Math.max(t.alpha, 0.45);
          ctx.stroke();
        } else {
          ctx.setLineDash([2, 2]);
          ctx.strokeStyle = c.ink3;
          ctx.globalAlpha = base * 0.8;
          ctx.stroke();
          ctx.setLineDash([]);
        }
        ctx.globalAlpha = base;
        const m = n.row.marks?.[w] ?? 0;
        if (m !== 0 && sr >= 12) {
          ctx.fillStyle = m > 0 ? c.up : c.down;
          ctx.font = `${Math.max(9, sr * 0.42)}px ${c.font}`;
          ctx.textAlign = 'center';
          ctx.textBaseline = 'middle';
          ctx.fillText(m > 0 ? '▲' : '▼', sx + sr * 0.78, sy - sr * 0.78);
          ctx.textAlign = 'start';
        }
      }
      if (pass !== 'dim') dropQueued(wanted);
      // 다른 섹터에도 걸친 종목 — 바깥 점선 고리.
      ctx.setLineDash([2, 3]);
      ctx.strokeStyle = c.ink2;
      ctx.lineWidth = 1;
      for (let i = 0; i < world.nodes.length; i++) {
        const n = world.nodes[i];
        if (!n.row.spans || (pass !== 'all' && L !== null && (L.nodes.has(i) ? pass === 'dim' : pass === 'lit'))) continue;
        const sr = S(n.r);
        if (sr < 3 || !inView(n.x, n.y, n.r)) continue;
        ctx.beginPath();
        ctx.arc(n.x * k + tx, n.y * k + ty, sr + 2.5, 0, Math.PI * 2);
        ctx.stroke();
      }
      ctx.setLineDash([]);
      ctx.globalAlpha = 1;
    };
    if (L === null) drawNodes('all');
    else {
      drawNodes('dim');
      drawNodes('lit');
    }

    // 종목 선: 동일 발행사 · 연계(실선) · 다른 섹터 걸침(점선, 켬 또는 선택 때).
    world.nodeEdges.forEach((e, i) => {
      const a = world.nodes[e.a];
      const b = world.nodes[e.b];
      const on = L?.nodeEdges.has(i) ?? false;
      ctx.strokeStyle = on ? c.accent : c.ink2;
      ctx.globalAlpha = L === null ? 0.55 : on ? 1 : 0.12;
      ctx.lineWidth = on ? 1.8 : 1;
      ctx.setLineDash(e.kind === 'LINKED' ? [6, 3] : []);
      ctx.beginPath();
      ctx.moveTo(a.x * k + tx, a.y * k + ty);
      ctx.lineTo(b.x * k + tx, b.y * k + ty);
      ctx.stroke();
    });
    ctx.setLineDash([1, 4]);
    world.spanEdges.forEach((e, i) => {
      const on = L?.spanEdges.has(i) ?? false;
      if (!on && !showSpans) return;
      const n = world.nodes[e.a];
      const b = world.blocks[e.b];
      ctx.strokeStyle = on ? c.accent : c.ink3;
      ctx.globalAlpha = on ? 0.95 : 0.35;
      ctx.lineWidth = on ? 1.4 : 1;
      ctx.beginPath();
      ctx.moveTo(n.x * k + tx, n.y * k + ty);
      ctx.lineTo((b.x + 1) * k + tx, (b.y + 1) * k + ty);
      ctx.stroke();
    });
    ctx.setLineDash([]);
    ctx.globalAlpha = 1;

    // 선택 고리.
    if (selection?.kind === 'node') {
      const n = world.nodes[selection.index];
      if (n) {
        ctx.strokeStyle = c.accent;
        ctx.lineWidth = 2.5;
        ctx.beginPath();
        ctx.arc(n.x * k + tx, n.y * k + ty, Math.max(S(n.r), 3) + 3, 0, Math.PI * 2);
        ctx.stroke();
      }
    } else if (selection?.kind === 'field') {
      const f = world.fields[selection.index];
      if (f) {
        ctx.strokeStyle = c.accent;
        ctx.lineWidth = 2;
        ctx.beginPath();
        ctx.arc(f.x * k + tx, f.y * k + ty, S(f.r) + 2, 0, Math.PI * 2);
        ctx.stroke();
      }
    }

    // 분야 이름(원이 충분히 클 때) · 종목 이름(큰 원부터, 겹치면 뺀다).
    ctx.textAlign = 'center';
    ctx.textBaseline = 'top';
    world.fields.forEach((f, i) => {
      const sr = S(f.r);
      if (sr < FIELD_LABEL_PX || !inView(f.x, f.y, f.r)) return;
      const dim = L !== null && !L.fields.has(i);
      ctx.globalAlpha = dim ? 0.35 : 0.95;
      ctx.font = `600 ${Math.min(14, Math.max(10, sr / 9))}px ${c.font}`;
      ctx.fillStyle = c.ink2;
      ctx.fillText(`${f.name} · ${f.members.length.toLocaleString('ko-KR')}`, f.x * k + tx, (f.y - f.r) * k + ty + 4);
    });
    ctx.globalAlpha = 1;
    const candidates: number[] = [];
    for (let i = 0; i < world.nodes.length; i++) {
      const n = world.nodes[i];
      if (S(n.r) >= LABEL_PX && inView(n.x, n.y, n.r)) candidates.push(i);
    }
    candidates.sort((a, b) => world.nodes[b].r - world.nodes[a].r);
    // 선택한 종목과 선으로 이어진 상대는 크기와 관계없이 이름을 먼저 싣는다.
    const first: number[] = [];
    if (selection?.kind === 'node') first.push(selection.index);
    if (L) for (const e of L.nodeEdges) for (const x of [world.nodeEdges[e].a, world.nodeEdges[e].b]) if (!first.includes(x)) first.push(x);
    const order = [...first.filter((i) => inView(world.nodes[i].x, world.nodes[i].y, world.nodes[i].r)), ...candidates.filter((i) => !first.includes(i))];
    const placed: [number, number, number, number][] = [];
    let budget = LABEL_BUDGET;
    ctx.lineJoin = 'round';
    for (const i of order) {
      if (budget <= 0) break;
      const n = world.nodes[i];
      const dim = L !== null && !L.nodes.has(i);
      const sx = n.x * k + tx;
      const sy = n.y * k + ty + S(n.r) + 2;
      ctx.font = `${first.includes(i) ? '700 12px' : '11px'} ${c.font}`;
      const tw = ctx.measureText(n.row.name).width;
      const box: [number, number, number, number] = [sx - tw / 2 - 2, sy, sx + tw / 2 + 2, sy + 13];
      if (placed.some((p) => !(box[2] < p[0] || box[0] > p[2] || box[3] < p[1] || box[1] > p[3]))) continue;
      placed.push(box);
      budget -= 1;
      const strong = first.includes(i);
      ctx.font = `${strong ? '700 12px' : '11px'} ${c.font}`;
      ctx.globalAlpha = dim ? 0.3 : 1;
      // 배경색 테두리(후광)로 로고·원 위에서도 읽히게.
      ctx.strokeStyle = c.bg;
      ctx.lineWidth = 3;
      ctx.strokeText(n.row.name, sx, sy);
      ctx.fillStyle = strong ? c.accent : dim ? c.ink3 : c.ink;
      ctx.fillText(n.row.name, sx, sy);
    }
    ctx.globalAlpha = 1;
    ctx.textAlign = 'start';
    lastDraw = Math.round((performance.now() - started) * 10) / 10;
  }

  // ── 좌표 · 맞히기 ──
  function local(clientX: number, clientY: number): { x: number; y: number } {
    const r = canvas.getBoundingClientRect();
    return { x: clientX - r.left, y: clientY - r.top };
  }

  function pick(sx: number, sy: number, touch: boolean): Selection {
    const x = (sx - cam.tx) / cam.k;
    const y = (sy - cam.ty) / cam.k;
    const n = grid.hit(x, y, (touch ? 14 : 5) / cam.k);
    if (n !== null) return { kind: 'node', index: n };
    const f = fieldAt(world, x, y);
    if (f !== null) return { kind: 'field', index: f };
    const b = blockAt(world, x, y);
    return b === null ? null : { kind: 'block', index: b };
  }

  function choose(sel: Selection): void {
    // 같은 것을 다시 누르면 선택을 푼다 — 카메라는 그대로.
    const same = sel !== null && selection !== null && sel.kind === selection.kind && sel.index === selection.index;
    onselect(same ? null : sel);
  }

  // ── 마우스 ──
  let drag: { x: number; y: number; tx: number; ty: number; moved: boolean } | null = null;

  function onpointerdown(e: PointerEvent): void {
    if (e.pointerType === 'touch' || e.button !== 0) return;
    canvas.setPointerCapture(e.pointerId);
    drag = { x: e.clientX, y: e.clientY, tx: cam.tx, ty: cam.ty, moved: false };
  }

  function onpointermove(e: PointerEvent): void {
    if (e.pointerType === 'touch') return;
    if (drag) {
      const dx = e.clientX - drag.x;
      const dy = e.clientY - drag.y;
      if (!drag.moved && Math.hypot(dx, dy) < 3) return;
      drag.moved = true;
      hover = null;
      cam = { k: cam.k, tx: drag.tx + dx, ty: drag.ty + dy };
      schedule();
      return;
    }
    const p = local(e.clientX, e.clientY);
    const x = (p.x - cam.tx) / cam.k;
    const y = (p.y - cam.ty) / cam.k;
    const n = grid.hit(x, y, 4 / cam.k);
    hover = n === null ? null : { index: n, x: p.x, y: p.y };
  }

  function onpointerup(e: PointerEvent): void {
    if (e.pointerType === 'touch' || !drag) return;
    const moved = drag.moved;
    drag = null;
    if (!moved) {
      const p = local(e.clientX, e.clientY);
      choose(pick(p.x, p.y, false));
    }
  }

  function ondblclick(e: MouseEvent): void {
    const p = local(e.clientX, e.clientY);
    const sel = pick(p.x, p.y, false);
    if (sel?.kind === 'node') onopen(sel.index);
  }

  function onwheel(e: WheelEvent): void {
    e.preventDefault();
    const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? 400 : 1;
    const p = local(e.clientX, e.clientY);
    if (Math.abs(e.deltaX) > Math.abs(e.deltaY) && !e.ctrlKey) {
      cam = { k: cam.k, tx: cam.tx - e.deltaX * unit, ty: cam.ty };
    } else {
      cam = zoomAt(cam, p.x, p.y, Math.exp(-Math.max(-3, Math.min(3, e.deltaY * unit * 0.0022))), minK, MAX_K);
    }
    hover = null;
    schedule();
  }

  // ── 터치(차트와 같은 판정: 가로로 시작 = 이동, 세로로 시작 = 페이지 스크롤, 두 손가락 = 핀치) ──
  type Touch2 = { d: number; mx: number; my: number; cam: Camera };
  type Mode =
    | { kind: 'pending'; x: number; y: number; cam: Camera }
    | { kind: 'pan'; x: number; y: number; cam: Camera }
    | { kind: 'pinch'; start: Touch2 }
    | { kind: 'scroll' }
    | { kind: 'done' };
  let mode: Mode | null = null;
  let press: ReturnType<typeof setTimeout> | null = null;
  let lastTap: { t: number; x: number; y: number } | null = null;
  let lastTouchAt = -Infinity;

  function cancelPress(): void {
    if (press) {
      clearTimeout(press);
      press = null;
    }
  }

  function pinchStart(e: TouchEvent): Touch2 {
    const [a, b] = [e.touches[0], e.touches[1]];
    const p = local((a.clientX + b.clientX) / 2, (a.clientY + b.clientY) / 2);
    return { d: Math.max(1, Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY)), mx: p.x, my: p.y, cam };
  }

  function ontouchstart(e: TouchEvent): void {
    lastTouchAt = performance.now();
    hover = null;
    if (e.touches.length >= 2) {
      e.preventDefault();
      cancelPress();
      mode = { kind: 'pinch', start: pinchStart(e) };
      return;
    }
    const t = e.touches[0];
    mode = { kind: 'pending', x: t.clientX, y: t.clientY, cam };
    cancelPress();
    press = setTimeout(() => {
      press = null;
      if (mode?.kind !== 'pending') return;
      // 길게 누르기 = 그 자리 선택(메뉴 없이).
      const p = local(t.clientX, t.clientY);
      mode = { kind: 'done' };
      choose(pick(p.x, p.y, true));
    }, 450);
  }

  function ontouchmove(e: TouchEvent): void {
    lastTouchAt = performance.now();
    const m = mode;
    if (!m) return;
    if (e.touches.length >= 2) {
      e.preventDefault();
      const s = m.kind === 'pinch' ? m.start : pinchStart(e);
      if (m.kind !== 'pinch') {
        cancelPress();
        mode = { kind: 'pinch', start: s };
      }
      const [a, b] = [e.touches[0], e.touches[1]];
      const d = Math.max(1, Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY));
      const p = local((a.clientX + b.clientX) / 2, (a.clientY + b.clientY) / 2);
      const k = Math.min(Math.max(s.cam.k * (d / s.d), minK), MAX_K);
      // 시작 때 두 손가락 가운데 있던 세계 점이 지금 가운데로 따라오게.
      const wx = (s.mx - s.cam.tx) / s.cam.k;
      const wy = (s.my - s.cam.ty) / s.cam.k;
      cam = { k, tx: p.x - wx * k, ty: p.y - wy * k };
      schedule();
      return;
    }
    const t = e.touches[0];
    switch (m.kind) {
      case 'pending': {
        const dx = t.clientX - m.x;
        const dy = t.clientY - m.y;
        if (Math.hypot(dx, dy) < 8) return;
        cancelPress();
        if (Math.abs(dy) > Math.abs(dx)) {
          mode = { kind: 'scroll' };
          return;
        }
        e.preventDefault();
        mode = { kind: 'pan', x: m.x, y: m.y, cam: m.cam };
        cam = { k: m.cam.k, tx: m.cam.tx + dx, ty: m.cam.ty + dy };
        schedule();
        return;
      }
      case 'pan':
        e.preventDefault();
        cam = { k: m.cam.k, tx: m.cam.tx + (t.clientX - m.x), ty: m.cam.ty + (t.clientY - m.y) };
        schedule();
        return;
      case 'pinch':
      case 'done':
        e.preventDefault();
        return;
      case 'scroll':
        return;
    }
  }

  function ontouchend(e: TouchEvent): void {
    lastTouchAt = performance.now();
    cancelPress();
    const m = mode;
    if (!m) return;
    if (e.touches.length > 0) {
      mode = { kind: 'done' };
      return;
    }
    mode = null;
    if (m.kind !== 'pending') return;
    e.preventDefault();
    const t = e.changedTouches[0];
    const p = local(t.clientX, t.clientY);
    const now = performance.now();
    if (lastTap && now - lastTap.t < 320 && Math.hypot(t.clientX - lastTap.x, t.clientY - lastTap.y) < 30) {
      // 두 번 탭 = 그 자리 두 배 확대(선택은 첫 탭 그대로).
      lastTap = null;
      cam = zoomAt(cam, p.x, p.y, 2, minK, MAX_K);
      schedule();
      return;
    }
    lastTap = { t: now, x: t.clientX, y: t.clientY };
    choose(pick(p.x, p.y, true));
  }

  function ontouchcancel(): void {
    cancelPress();
    mode = null;
  }

  function oncontextmenu(e: MouseEvent): void {
    if (performance.now() - lastTouchAt < 1500) e.preventDefault();
  }

  function resize(): void {
    const r = wrap.getBoundingClientRect();
    const next = Math.max(1, Math.round(r.width));
    dpr = Math.min(window_.devicePixelRatio || 1, 2);
    canvas.width = Math.round(next * dpr);
    canvas.height = Math.round(height * dpr);
    canvas.style.width = `${next}px`;
    canvas.style.height = `${height}px`;
    if (!fitted || next !== width) {
      width = next;
      if (!fitted) {
        fitted = true;
        fitAll();
      }
    }
    schedule();
  }

  const window_ = globalThis as unknown as Window;

  onMount(() => {
    resize();
    const ro = new ResizeObserver(() => resize());
    ro.observe(wrap);
    canvas.addEventListener('wheel', onwheel, { passive: false });
    canvas.addEventListener('touchstart', ontouchstart, { passive: false });
    canvas.addEventListener('touchmove', ontouchmove, { passive: false });
    canvas.addEventListener('touchend', ontouchend, { passive: false });
    canvas.addEventListener('touchcancel', ontouchcancel);
    onLogoReady(schedule);
    return () => {
      ro.disconnect();
      canvas.removeEventListener('wheel', onwheel);
      canvas.removeEventListener('touchstart', ontouchstart);
      canvas.removeEventListener('touchmove', ontouchmove);
      canvas.removeEventListener('touchend', ontouchend);
      canvas.removeEventListener('touchcancel', ontouchcancel);
      onLogoReady(null);
      if (raf) cancelAnimationFrame(raf);
    };
  });

  // 값·선택·보기가 바뀌면 다시 그린다(카메라는 그대로).
  $effect(() => {
    void world;
    void window;
    void basis;
    void selection;
    void showSpans;
    void hl;
    schedule();
  });

  $effect(() => {
    void height;
    if (canvas) resize();
  });

  let lastFitKey: string | null = null;
  $effect(() => {
    const key = fitKey;
    if (lastFitKey !== null && key !== lastFitKey && canvas) fitAll();
    lastFitKey = key;
  });

  const hoverRow = $derived(hover ? world.nodes[hover.index] : null);
</script>

<div class="cv" bind:this={wrap} role="img" aria-label={label} data-draw-ms={lastDraw} data-nodes={world.nodes.length}>
  <canvas bind:this={canvas} aria-hidden="true" {onpointerdown} {onpointermove} {onpointerup} {ondblclick} {oncontextmenu} onpointerleave={() => (hover = null)}></canvas>
  {#if hover && hoverRow}
    {@const wi = WINDOW_INDEX[window] ?? 0}
    <div class="tip tnum" style:left="{Math.min(hover.x + 12, width - 200)}px" style:top="{hover.y + 12}px" aria-hidden="true">
      <b>{hoverRow.row.name}</b> <span class="mono">{hoverRow.row.code}</span>
      <span>{window}세션 {pctText(hoverRow.row.ret[wi]) ?? '값 없음'}</span>
      <span>섹터 대비 {pctText(hoverRow.row.vs_sector[wi], '%p') ?? '—'} · 분야 대비 {pctText(hoverRow.row.vs_field[wi], '%p') ?? '—'}</span>
    </div>
  {/if}
</div>

<style>
  .cv {
    position: relative;
    min-width: 0;
    -webkit-user-select: none;
    user-select: none;
    -webkit-touch-callout: none;
    -webkit-tap-highlight-color: transparent;
  }

  /* 세로 한 손가락 = 페이지 스크롤(브라우저), 가로·두 손가락 = 그림(코드). */
  canvas {
    display: block;
    width: 100%;
    touch-action: pan-y;
    cursor: grab;
    border-top: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
  }

  canvas:active {
    cursor: grabbing;
  }

  .tip {
    position: absolute;
    display: grid;
    gap: 1px;
    max-width: 240px;
    padding: 6px 8px;
    background: var(--s2);
    border: 1px solid var(--line2);
    border-radius: 6px;
    font-size: var(--fs-12);
    color: var(--ink2);
    pointer-events: none;
    z-index: 2;
  }

  .tip b {
    color: var(--ink);
  }

  .mono {
    font-family: var(--f-mono);
    font-size: 0.92em;
  }

  .tnum {
    font-variant-numeric: tabular-nums;
  }
</style>
