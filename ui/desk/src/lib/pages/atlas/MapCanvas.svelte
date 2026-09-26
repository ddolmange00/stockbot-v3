<script lang="ts">
  /**
   * M1 시장 지도 캔버스 — plan/UI.md §5.7. 좌표·반지름은 서버(`ui.market_map.v1` 의 x·y·r)가 준 그대로 그린다(배치 계산 없음).
   * 의미 줌: 멀리서는 업종 원과 점, 가까이 가면 종목 이름(원이 화면에서 충분히 클 때만, 큰 원부터 · 최대 200개).
   * 강조(#13): `highlight` 가 있으면 그 종목만 진하게, 나머지는 흐리게 — 전 종목이 뜨지 않는다. 범례 필터(`sectorFilter`)도 같은 방식.
   * 색은 의미에만(§10): 크롬·점은 무채색, 선택 = accent, 러너가 아는 종목 = 얇은 고리. 등락 색은 생산자가 없어 쓰지 않는다.
   * 조작: 휠 = 확대(커서 기준) · 끌기 = 이동 · 클릭 = 선택 · 업종 원 빈 곳 클릭 = 그 업종 확대 · 더블클릭 = 전체 보기.
   * 그리기는 값이 바뀌거나 조작할 때만(requestAnimationFrame 한 번) — 멈춰 있을 때 프레임을 쓰지 않는다.
   */
  import { onMount } from 'svelte';
  import type { MarketMapData } from '../../data/atlas';
  import { groupLabel, labelOrder } from './view';

  let {
    data,
    highlight,
    selected,
    sectorFilter,
    onselect,
    onhover,
  }: {
    data: MarketMapData;
    highlight: Set<number> | null;
    selected: number | null;
    sectorFilter: number | null;
    onselect: (index: number | null) => void;
    onhover: (hit: { index: number; x: number; y: number } | null) => void;
  } = $props();

  let wrap: HTMLDivElement;
  let canvas: HTMLCanvasElement;
  let width = 1;
  let height = 1;
  let dpr = 1;
  let scale = 1;
  let tx = 0;
  let ty = 0;
  let raf = 0;
  let order: ArrayLike<number> = [];
  let fitted = false;

  const LABEL_NODE_PX = 16;
  const LABEL_BUDGET = 200;
  const SECTOR_LABEL_PX = 36;

  function colors() {
    const s = getComputedStyle(wrap);
    const v = (name: string, fallback: string) => s.getPropertyValue(name).trim() || fallback;
    return {
      ink: v('--ink', '#ecebe7'),
      ink2: v('--ink2', '#b5b3ad'),
      ink3: v('--ink3', '#7d7b76'),
      accent: v('--accent', '#8b7cf6'),
      line: v('--line', '#2a2a2c'),
      line2: v('--line2', '#3a3a3d'),
      bg: v('--bg', '#0b0b0c'),
      font: v('--f-sans', 'system-ui, sans-serif'),
    };
  }

  function fit(bounds: readonly [number, number, number, number] = data.layout.bounds): void {
    const [x0, y0, x1, y1] = bounds;
    const bw = Math.max(x1 - x0, 1);
    const bh = Math.max(y1 - y0, 1);
    scale = Math.min(width / (bw * 1.06), height / (bh * 1.06));
    tx = width / 2 - ((x0 + x1) / 2) * scale;
    ty = height / 2 - ((y0 + y1) / 2) * scale;
    schedule();
  }

  /** 종목 하나로 다가간다(검색 결과를 골랐을 때). */
  export function focusNode(index: number): void {
    const n = data.nodes[index];
    if (!n) return;
    const g = data.sectors[n.sector];
    if (g && g.x !== null && g.y !== null && g.r !== null) fit([g.x - g.r, g.y - g.r, g.x + g.r, g.y + g.r]);
    else fit([n.x - 20 * n.r, n.y - 20 * n.r, n.x + 20 * n.r, n.y + 20 * n.r]);
  }

  export function resetView(): void {
    fit();
  }

  function schedule(): void {
    if (raf) return;
    raf = requestAnimationFrame(() => {
      raf = 0;
      draw();
    });
  }

  function dimmed(i: number): boolean {
    if (highlight !== null) return !highlight.has(i);
    if (sectorFilter !== null) return data.nodes[i].sector !== sectorFilter;
    return false;
  }

  function draw(): void {
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    const c = colors();
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, width, height);
    const minX = -tx / scale;
    const minY = -ty / scale;
    const maxX = (width - tx) / scale;
    const maxY = (height - ty) / scale;
    const visible = (x: number, y: number, r: number) => x + r >= minX && x - r <= maxX && y + r >= minY && y - r <= maxY;

    // 업종 원(테두리만).
    ctx.lineWidth = 1;
    data.sectors.forEach((g, gi) => {
      if (g.x === null || g.y === null || g.r === null || !visible(g.x, g.y, g.r)) return;
      const faint = sectorFilter !== null && sectorFilter !== gi;
      ctx.globalAlpha = faint ? 0.35 : 1;
      ctx.strokeStyle = g.connects ? c.line2 : c.line;
      ctx.setLineDash(g.connects ? [] : [4, 4]);
      ctx.beginPath();
      ctx.arc(g.x * scale + tx, g.y * scale + ty, g.r * scale, 0, Math.PI * 2);
      ctx.stroke();
    });
    ctx.setLineDash([]);

    // 종목 점: 흐린 것 → 보통 → 강조 → 선택 순서로(위에 올 것이 나중).
    const passes: [boolean, string][] = [
      [true, c.ink3],
      [false, c.ink3],
    ];
    for (const [dim, color] of passes) {
      ctx.globalAlpha = dim ? 0.12 : 1;
      ctx.fillStyle = highlight !== null && !dim ? c.ink2 : color;
      ctx.beginPath();
      for (let i = 0; i < data.nodes.length; i++) {
        if (dimmed(i) !== dim) continue;
        const n = data.nodes[i];
        if (!visible(n.x, n.y, n.r)) continue;
        const r = Math.max(n.r * scale, 0.8);
        const x = n.x * scale + tx;
        const y = n.y * scale + ty;
        ctx.moveTo(x + r, y);
        ctx.arc(x, y, r, 0, Math.PI * 2);
      }
      ctx.fill();
    }
    // 러너가 아는 종목 = 얇은 고리(흐린 종목은 고리도 흐리게).
    ctx.lineWidth = 1.5;
    ctx.strokeStyle = c.ink2;
    for (let i = 0; i < data.nodes.length; i++) {
      const n = data.nodes[i];
      if (n.bot === null || !visible(n.x, n.y, n.r)) continue;
      ctx.globalAlpha = dimmed(i) ? 0.2 : 1;
      ctx.beginPath();
      ctx.arc(n.x * scale + tx, n.y * scale + ty, Math.max(n.r * scale, 1.5) + 2.5, 0, Math.PI * 2);
      ctx.stroke();
    }
    if (selected !== null && data.nodes[selected]) {
      const n = data.nodes[selected];
      ctx.globalAlpha = 1;
      ctx.fillStyle = c.accent;
      ctx.beginPath();
      ctx.arc(n.x * scale + tx, n.y * scale + ty, Math.max(n.r * scale, 2.5), 0, Math.PI * 2);
      ctx.fill();
      ctx.strokeStyle = c.accent;
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.arc(n.x * scale + tx, n.y * scale + ty, Math.max(n.r * scale, 2.5) + 5, 0, Math.PI * 2);
      ctx.stroke();
    }

    // 라벨 — 업종 이름(원 위쪽), 종목 이름(큰 원부터, 겹치면 건너뜀).
    ctx.globalAlpha = 1;
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    const boxes: number[] = [];
    const free = (x0: number, y0: number, x1: number, y1: number) => {
      for (let k = 0; k < boxes.length; k += 4) {
        if (x0 < boxes[k + 2] && x1 > boxes[k] && y0 < boxes[k + 3] && y1 > boxes[k + 1]) return false;
      }
      boxes.push(x0, y0, x1, y1);
      return true;
    };
    // 글자 뒤 바탕색 테두리 — 밝은 점 위에서도 읽히게.
    ctx.lineJoin = 'round';
    ctx.lineWidth = 3;
    ctx.strokeStyle = c.bg;
    ctx.font = `600 13px ${c.font}`;
    ctx.fillStyle = c.ink2;
    data.sectors.forEach((g) => {
      if (g.x === null || g.y === null || g.r === null) return;
      if (g.r * 2 * scale < SECTOR_LABEL_PX || !visible(g.x, g.y, g.r)) return;
      const text = `${groupLabel(g)} ${g.count.toLocaleString('ko-KR')}`;
      const x = g.x * scale + tx;
      const y = (g.y - g.r) * scale + ty - 10;
      const w = ctx.measureText(text).width / 2 + 4;
      if (free(x - w, y - 9, x + w, y + 9)) {
        ctx.strokeText(text, x, y);
        ctx.fillText(text, x, y);
      }
    });
    ctx.font = `12px ${c.font}`;
    let budget = LABEL_BUDGET;
    const label = (i: number, force: boolean) => {
      const n = data.nodes[i];
      const rpx = n.r * scale;
      if ((!force && rpx < LABEL_NODE_PX) || !visible(n.x, n.y, n.r)) return;
      const x = n.x * scale + tx;
      const y = n.y * scale + ty;
      const w = ctx.measureText(n.name).width / 2 + 3;
      if (!free(x - w, y - 8, x + w, y + 8)) return;
      ctx.globalAlpha = dimmed(i) ? 0.25 : 1;
      ctx.fillStyle = selected === i ? c.accent : c.ink;
      const ly = force && rpx < LABEL_NODE_PX ? y - rpx - 9 : y;
      ctx.strokeText(n.name, x, ly);
      ctx.fillText(n.name, x, ly);
      budget -= 1;
    };
    if (selected !== null) label(selected, true);
    if (highlight !== null && highlight.size <= 60) for (const i of highlight) if (budget > 0) label(i, true);
    for (let k = 0; k < order.length && budget > 0; k++) label(order[k], false);
    ctx.globalAlpha = 1;
  }

  function pick(clientX: number, clientY: number): number | null {
    const rect = canvas.getBoundingClientRect();
    const wx = (clientX - rect.left - tx) / scale;
    const wy = (clientY - rect.top - ty) / scale;
    let best: number | null = null;
    let bestD = Infinity;
    const slack = 4 / scale;
    for (let i = 0; i < data.nodes.length; i++) {
      const n = data.nodes[i];
      const d = Math.hypot(n.x - wx, n.y - wy) - n.r;
      if (d <= slack && d < bestD) {
        best = i;
        bestD = d;
      }
    }
    return best;
  }

  function sectorAt(clientX: number, clientY: number): number | null {
    const rect = canvas.getBoundingClientRect();
    const wx = (clientX - rect.left - tx) / scale;
    const wy = (clientY - rect.top - ty) / scale;
    const hit = data.sectors.findIndex((g) => g.x !== null && g.y !== null && g.r !== null && Math.hypot(g.x - wx, g.y - wy) <= g.r);
    return hit >= 0 ? hit : null;
  }

  let drag: { x: number; y: number; tx: number; ty: number; moved: boolean } | null = null;

  function onPointerDown(e: PointerEvent): void {
    canvas.setPointerCapture(e.pointerId);
    drag = { x: e.clientX, y: e.clientY, tx, ty, moved: false };
  }

  function onPointerMove(e: PointerEvent): void {
    if (drag) {
      const dx = e.clientX - drag.x;
      const dy = e.clientY - drag.y;
      if (!drag.moved && Math.hypot(dx, dy) > 4) drag.moved = true;
      if (drag.moved) {
        tx = drag.tx + dx;
        ty = drag.ty + dy;
        onhover(null);
        schedule();
        return;
      }
    }
    const hit = pick(e.clientX, e.clientY);
    const rect = wrap.getBoundingClientRect();
    onhover(hit === null ? null : { index: hit, x: e.clientX - rect.left, y: e.clientY - rect.top });
  }

  function onPointerUp(e: PointerEvent): void {
    const was = drag;
    drag = null;
    if (!was || was.moved) return;
    const hit = pick(e.clientX, e.clientY);
    if (hit !== null) {
      onselect(hit);
      return;
    }
    const sector = sectorAt(e.clientX, e.clientY);
    if (sector !== null) {
      const g = data.sectors[sector];
      if (g.x !== null && g.y !== null && g.r !== null) fit([g.x - g.r, g.y - g.r, g.x + g.r, g.y + g.r]);
    } else {
      onselect(null);
    }
  }

  function onWheel(e: WheelEvent): void {
    e.preventDefault();
    const rect = canvas.getBoundingClientRect();
    const mx = e.clientX - rect.left;
    const my = e.clientY - rect.top;
    const factor = Math.exp(-e.deltaY * 0.0015);
    const next = Math.min(Math.max(scale * factor, 1e-4), 50);
    tx = mx - ((mx - tx) * next) / scale;
    ty = my - ((my - ty) * next) / scale;
    scale = next;
    schedule();
  }

  onMount(() => {
    const ro = new ResizeObserver(() => {
      const r = wrap.getBoundingClientRect();
      width = Math.max(1, r.width);
      height = Math.max(1, r.height);
      dpr = window.devicePixelRatio || 1;
      canvas.width = Math.round(width * dpr);
      canvas.height = Math.round(height * dpr);
      canvas.style.width = `${width}px`;
      canvas.style.height = `${height}px`;
      if (!fitted) {
        fitted = true;
        fit();
      } else schedule();
    });
    ro.observe(wrap);
    canvas.addEventListener('wheel', onWheel, { passive: false });
    return () => {
      ro.disconnect();
      canvas.removeEventListener('wheel', onWheel);
      if (raf) cancelAnimationFrame(raf);
    };
  });

  // 새 스냅샷(다른 시장·새 좌표)이면 라벨 순서를 다시 만들고 전체 보기로.
  let seen: MarketMapData | null = null;
  $effect(() => {
    const d = data;
    if (d !== seen) {
      const marketChanged = seen === null || seen.market !== d.market;
      seen = d;
      order = labelOrder(d.nodes);
      if (fitted && marketChanged) fit();
      else schedule();
    }
  });

  $effect(() => {
    void highlight;
    void selected;
    void sectorFilter;
    schedule();
  });
</script>

<div
  class="map"
  bind:this={wrap}
  role="application"
  aria-label="{data.market === 'KR' ? '국장' : '미장'} 시장 지도 — 종목 {data.nodes.length.toLocaleString('ko-KR')}개, 업종 {data.sectors.length}개. 옆 목록으로도 고를 수 있습니다."
  ondblclick={() => fit()}
  onpointerdown={onPointerDown}
  onpointermove={onPointerMove}
  onpointerup={onPointerUp}
  onpointerleave={() => onhover(null)}
>
  <canvas bind:this={canvas} aria-hidden="true"></canvas>
</div>

<style>
  .map {
    position: relative;
    width: 100%;
    height: 100%;
    min-height: 420px;
    overflow: hidden;
    touch-action: none;
    cursor: grab;
  }

  .map:active {
    cursor: grabbing;
  }

  canvas {
    display: block;
  }
</style>
