<script lang="ts" module>
  /** 겹쳐 그리는 수평선 — 서버가 준 가격(10진 문자열)과 그 출처 이름. `key` 는 카드 강조에 쓰는 식별자. */
  export interface Level {
    key: string;
    price: string;
    label: string;
    tone: 'entry' | 'stop' | 'target' | 'avg';
  }

  /** 봉 위 핀(공시 등) — 날짜(거래일)로 붙는다. */
  export interface Mark {
    id: string;
    date: string;
    label: string;
  }

  /** 겹침 토글 — 켠 것만 그린다(값은 서버 `overlays`). */
  export interface OverlayShow {
    ma?: boolean;
    bollinger?: boolean;
    profile?: boolean;
    swings?: boolean;
    range?: boolean;
  }

  /** 이동평균 창별 선 색(범례와 같은 값). */
  export const MA_COLORS: Readonly<Record<number, string>> = { 5: '#b69cff', 20: '#e2c66d', 60: '#2ad4c4', 120: '#d98be0' };
</script>

<script lang="ts">
  /**
   * 캔들 차트(캔버스) — 서버 봉을 그대로 그린다(§5.4 A1 · 차트 탭 · P-01 미니 · 후보 미니).
   * 한국 관례 색(상승 빨강 · 하락 파랑), 마지막 종가 점선 + 축 태그, 서버 레벨 선 + 오른쪽 이름표, 거래량 막대, 공시 핀.
   * 겹침(이동평균 · 볼린저 · 매물대 · 스윙 지지/저항 · 52주 고저)은 서버 `overlays` 값만 그린다 — 화면이 지표를 계산하지 않는다.
   * 상호작용(interactive) — 확대 범위에 맞춰 가격 축·거래량·겹침이 같은 창으로 다시 그려진다:
   * - PC: 휠 = 커서 기준 확대/축소(트랙패드 가로 = 이동) · 드래그 = 이동 · 더블클릭 = 처음 범위 · 봉 위 = 십자선 + 그 봉의 시고저종·거래량·등락률.
   * - 터치: 두 손가락 = 핀치 확대(중심 기준, 중심이 움직이면 함께 이동) · 한 손가락 가로 = 이동 · 세로 = 페이지 스크롤(빼앗지 않음 —
   *   첫 움직임의 방향으로 판정하고 가로일 때만 preventDefault) · 탭/길게 누르기 = 십자선(길게 누른 채 끌면 따라감) · 두 번 탭 = 처음 범위.
   * - 기간 단추(일봉 3개월·6개월·1년·전체 / 분봉 1일·3일·5일·전체) — 서버 봉의 날짜로 센 봉 수만큼 보인다.
   * - 레벨 위 = `onlevel`. 차트·판독줄 글자는 선택되지 않고, 길게 누르기 메뉴(복사·찾아보기)를 띄우지 않는다.
   */
  import { onMount } from 'svelte';
  import type { Bar, ChartOverlays } from '../../data/instrument';
  import { PERIOD_LABEL, clampWindow, decimals, gestureAxis, panEnd, periodSpan, periodsFor, plotBars, priceRange, ticks, zoomWindow, type Period } from './chart';
  import { priceText } from './view';

  let {
    bars,
    levels = [],
    marks = [],
    height = 360,
    interactive = true,
    initialSpan = 120,
    label,
    overlays = null,
    show = {},
    onlevel,
    onmark,
  }: {
    bars: readonly Bar[];
    levels?: readonly Level[];
    marks?: readonly Mark[];
    height?: number;
    interactive?: boolean;
    initialSpan?: number;
    label: string;
    overlays?: ChartOverlays | null;
    show?: OverlayShow;
    onlevel?: (key: string | null) => void;
    onmark?: (id: string) => void;
  } = $props();

  const AXIS_W = 72;
  const DATE_H = 18;

  let host: HTMLDivElement;
  let canvas: HTMLCanvasElement;
  let width = $state(0);
  const plot = $derived(plotBars(bars));
  // 축 글자 자릿수 — 서버 자릿수를 넘지 않고, 1 이상 가격은 둘째 자리까지(미장 4자리 원값은 판독줄·툴팁).
  const digits = $derived(Math.min(decimals(bars), Math.abs(Number(bars.at(-1)?.close ?? 0)) >= 1 ? 2 : 4));
  const fmt = $derived(new Intl.NumberFormat('en-US', { minimumFractionDigits: digits, maximumFractionDigits: digits }));
  // 보이는 창 — 끝(end, 봉 번호 다음)과 폭(span). 휠·핀치의 작은 변화가 반올림에 먹히지 않게 소수로 누적한다(그릴 때 정수 봉).
  let end = $state(Number.POSITIVE_INFINITY);
  let span = $state(120);
  let hover = $state<number | null>(null);
  let pointerY = $state<number | null>(null);
  let pointerX = $state(0);
  let hoverLevel: string | null = null;

  $effect(() => {
    // 봉이 바뀌면(다른 종목·시간틀) 처음 보기로.
    void bars;
    end = Number.POSITIVE_INFINITY;
    span = initialSpan;
    hover = null;
  });

  const view = $derived(clampWindow(plot.length, Number.isFinite(end) ? end : plot.length, span));
  const visible = $derived(plot.slice(view.from, view.to));
  // 참고 선(지지·저항·52주 고저) — 보이는 봉 가까이 있을 때만 축에 넣는다(priceRange `near`).
  const nearLevels = $derived.by(() => {
    const out: number[] = [];
    if (overlays && show.swings && overlays.swings) {
      for (const p of [overlays.swings.support, overlays.swings.resistance]) if (p !== null) out.push(Number(p));
    }
    if (overlays && show.range && overlays.range_52w) {
      for (const p of [overlays.range_52w.high, overlays.range_52w.low]) if (p !== null) out.push(Number(p));
    }
    return out.filter((n) => Number.isFinite(n));
  });
  // 볼린저 = 보이는 창 안의 값만(확대 범위와 같은 봉).
  const extraLevels = $derived.by(() => {
    const out: number[] = [];
    if (overlays && show.bollinger && overlays.bollinger) {
      for (let i = view.from; i < view.to; i++) {
        const u = overlays.bollinger.upper[i];
        const l = overlays.bollinger.lower[i];
        if (u !== null && u !== undefined) out.push(u);
        if (l !== null && l !== undefined) out.push(l);
      }
    }
    return out.filter((n) => Number.isFinite(n));
  });
  const levelPrices = $derived([...levels.map((l) => Number(l.price)).filter((n) => Number.isFinite(n)), ...extraLevels]);
  const range = $derived(priceRange(visible, levelPrices, nearLevels));
  const volH = $derived(interactive ? Math.round(height * 0.16) : Math.round(height * 0.18));
  const priceH = $derived(height - volH - DATE_H);
  const plotW = $derived(Math.max(0, width - AXIS_W));
  const step = $derived(visible.length ? plotW / visible.length : 0);

  function y(price: number): number {
    return 4 + (1 - (price - range.lo) / (range.hi - range.lo || 1)) * (priceH - 8);
  }

  function priceAt(py: number): number {
    return range.lo + (1 - (py - 4) / (priceH - 8)) * (range.hi - range.lo);
  }

  function colors() {
    const s = getComputedStyle(host);
    const v = (name: string, fallback: string) => s.getPropertyValue(name).trim() || fallback;
    return {
      up: v('--up', '#ff5468'),
      down: v('--down', '#4a8dff'),
      ink: v('--ink', '#ecebe7'),
      ink2: v('--ink2', '#a8a6a1'),
      ink3: v('--ink3', '#7f7d78'),
      line: v('--line', '#232325'),
      line2: v('--line2', '#313134'),
      bg: v('--bg', '#0b0b0c'),
      accent: v('--accent', '#b69cff'),
      ok: v('--ok', '#34d1a4'),
      warn: v('--warn', '#f5a524'),
      crit: v('--crit', '#ff7a45'),
      mono: v('--f-mono', 'monospace'),
    };
  }

  function toneColor(c: ReturnType<typeof colors>, tone: Level['tone']): string {
    return tone === 'entry' ? c.accent : tone === 'stop' ? c.warn : tone === 'target' ? c.ok : c.ink2;
  }

  /** 봉 이름표 — 일봉 "YYYY-MM-DD", 분봉 "MM.DD HH:MM". */
  function barLabel(b: Bar): string {
    return b.time ? `${b.date.slice(5, 7)}.${b.date.slice(8, 10)} ${b.time}` : b.date;
  }

  function hline(ctx: CanvasRenderingContext2D, price: number, color: string, dash: number[], text: string | null, align: 'left' | 'right' = 'right') {
    if (!Number.isFinite(price) || price < range.lo || price > range.hi) return;
    const ly = Math.round(y(price)) + 0.5;
    ctx.save();
    ctx.setLineDash(dash);
    ctx.strokeStyle = color;
    ctx.beginPath();
    ctx.moveTo(0, ly);
    ctx.lineTo(plotW, ly);
    ctx.stroke();
    if (text) {
      const tx = align === 'right' ? plotW - 4 : 4;
      const w = ctx.measureText(text).width;
      ctx.fillStyle = getComputedStyle(host).getPropertyValue('--bg').trim() || '#0b0b0c';
      ctx.globalAlpha = 0.78;
      ctx.fillRect(align === 'right' ? tx - w - 3 : tx - 3, ly - 15, w + 6, 14);
      ctx.globalAlpha = 1;
      ctx.fillStyle = color;
      ctx.textAlign = align;
      ctx.fillText(text, tx, ly - 8);
    }
    ctx.restore();
  }

  function series(ctx: CanvasRenderingContext2D, values: readonly (number | null)[], color: string, widthPx = 1.25) {
    ctx.save();
    // 확대한 창의 가격 축 밖으로 나간 선(예: 긴 이동평균)은 가격 칸 안에서 자른다 — 날짜 축·거래량 칸을 넘지 않게.
    ctx.beginPath();
    ctx.rect(0, 0, plotW, priceH);
    ctx.clip();
    ctx.strokeStyle = color;
    ctx.lineWidth = widthPx;
    ctx.beginPath();
    let open = false;
    for (let i = view.from; i < view.to; i++) {
      const v = values[i];
      if (v === null || v === undefined || !Number.isFinite(v)) {
        open = false;
        continue;
      }
      const x = (i - view.from) * step + step / 2;
      const py = y(v);
      if (open) ctx.lineTo(x, py);
      else ctx.moveTo(x, py);
      open = true;
    }
    ctx.stroke();
    ctx.restore();
  }

  function draw() {
    if (!canvas || width <= 0) return;
    const dpr = window.devicePixelRatio || 1;
    canvas.width = Math.round(width * dpr);
    canvas.height = Math.round(height * dpr);
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, width, height);
    const c = colors();
    ctx.font = `11px ${c.mono}`;
    ctx.textBaseline = 'middle';
    // 격자 + 가격 축
    for (const t of ticks(range.lo, range.hi, interactive ? 5 : 3)) {
      const ty = Math.round(y(t)) + 0.5;
      ctx.strokeStyle = c.line;
      ctx.lineWidth = 1;
      ctx.beginPath();
      ctx.moveTo(0, ty);
      ctx.lineTo(plotW, ty);
      ctx.stroke();
      ctx.fillStyle = c.ink3;
      ctx.textAlign = 'left';
      ctx.fillText(fmt.format(t), plotW + 6, ty);
    }
    // 매물대(가격대별 거래량) — 봉 뒤에 오른쪽에서 왼쪽으로
    const vp = overlays?.volume_profile;
    if (show.profile && vp?.bins?.length) {
      const maxShare = Math.max(...vp.bins.map((b) => b.share), 1e-9);
      const maxW = plotW * 0.24;
      vp.bins.forEach((b, i) => {
        const top = y(b.hi);
        const bottom = y(b.lo);
        if (bottom < 0 || top > priceH) return;
        const w = (b.share / maxShare) * maxW;
        ctx.fillStyle = i === vp.poc_index ? c.ink2 : c.ink3;
        ctx.globalAlpha = i === vp.poc_index ? 0.34 : 0.18;
        ctx.fillRect(plotW - w, top + 0.5, w, Math.max(1, bottom - top - 1));
      });
      ctx.globalAlpha = 1;
    }
    // 볼린저
    const bb = overlays?.bollinger;
    if (show.bollinger && bb) {
      ctx.save();
      ctx.setLineDash([2, 3]);
      series(ctx, bb.upper, c.ink3, 1);
      series(ctx, bb.lower, c.ink3, 1);
      ctx.restore();
      series(ctx, bb.mid, c.line2, 1);
    }
    // 거래량
    const vMax = Math.max(1, ...visible.map((b) => b.v));
    const body = Math.max(1, Math.min(12, step * 0.7));
    visible.forEach((b, i) => {
      const x = i * step + step / 2;
      const upBar = b.c >= b.o;
      ctx.fillStyle = upBar ? c.up : c.down;
      ctx.globalAlpha = 0.35;
      const vh = (b.v / vMax) * (volH - 4);
      ctx.fillRect(x - body / 2, priceH + DATE_H + volH - vh, body, vh);
      ctx.globalAlpha = 1;
      // 캔들
      ctx.strokeStyle = upBar ? c.up : c.down;
      ctx.beginPath();
      ctx.moveTo(Math.round(x) + 0.5, y(b.h));
      ctx.lineTo(Math.round(x) + 0.5, y(b.l));
      ctx.stroke();
      const top = y(Math.max(b.o, b.c));
      const bh = Math.max(1, y(Math.min(b.o, b.c)) - top);
      ctx.fillRect(x - body / 2, top, body, bh);
    });
    // 이동평균
    if (show.ma && overlays) {
      for (const m of overlays.ma) series(ctx, m.values, MA_COLORS[m.window] ?? c.ink2);
    }
    // 날짜 축
    ctx.fillStyle = c.ink3;
    const dateY = priceH + DATE_H / 2;
    if (visible.length) {
      const n = interactive ? Math.max(2, Math.min(6, Math.floor(plotW / 110))) : 2;
      const picks = [...new Set(Array.from({ length: n }, (_, k) => Math.round((k * (visible.length - 1)) / (n - 1))))];
      picks.forEach((i, k) => {
        ctx.textAlign = k === 0 ? 'left' : k === picks.length - 1 ? 'right' : 'center';
        ctx.fillText(barLabel(visible[i].bar), Math.min(Math.max(i * step + step / 2, 0), plotW), dateY);
      });
    }
    // 공시 핀
    const index = new Map(visible.map((b, i) => [b.bar.date, i]));
    for (const m of marks) {
      const i = index.get(m.date);
      if (i === undefined) continue;
      const x = i * step + step / 2;
      const py = y(visible[i].h) - 8;
      ctx.fillStyle = c.accent;
      ctx.beginPath();
      ctx.moveTo(x, py + 5);
      ctx.lineTo(x - 4, py - 2);
      ctx.lineTo(x + 4, py - 2);
      ctx.closePath();
      ctx.fill();
    }
    // 스윙 고저 점 + 가장 가까운 지지·저항
    const sw = overlays?.swings;
    if (show.swings && sw) {
      // 서버 봉 이름표 = 일봉 "YYYY-MM-DD" · 분봉 "YYYY-MM-DD HH:MM".
      const dates = new Map(visible.map((b, i) => [b.bar.time ? `${b.bar.date} ${b.bar.time}` : b.bar.date, i]));
      for (const p of sw.pivots ?? []) {
        const i = p.date === null ? undefined : dates.get(p.date);
        if (i === undefined) continue;
        const x = i * step + step / 2;
        const price = Number(p.price);
        ctx.fillStyle = c.ink2;
        ctx.beginPath();
        if (p.kind === 'HIGH') {
          const py = y(price) - 6;
          ctx.moveTo(x, py + 4);
          ctx.lineTo(x - 3.5, py - 2);
          ctx.lineTo(x + 3.5, py - 2);
        } else {
          const py = y(price) + 6;
          ctx.moveTo(x, py - 4);
          ctx.lineTo(x - 3.5, py + 2);
          ctx.lineTo(x + 3.5, py + 2);
        }
        ctx.closePath();
        ctx.fill();
      }
      if (sw.support !== null) hline(ctx, Number(sw.support), c.ok, [6, 3], `지지 ${priceText(sw.support)}`, 'left');
      if (sw.resistance !== null) hline(ctx, Number(sw.resistance), c.crit, [6, 3], `저항 ${priceText(sw.resistance)}`, 'left');
    }
    // 52주 고저
    const r52 = overlays?.range_52w;
    if (show.range && r52) {
      if (r52.high !== null) hline(ctx, Number(r52.high), c.ink2, [1, 3], `52주 고 ${priceText(r52.high)}`, 'left');
      if (r52.low !== null) hline(ctx, Number(r52.low), c.ink2, [1, 3], `52주 저 ${priceText(r52.low)}`, 'left');
    }
    // 서버 레벨
    for (const l of levels) hline(ctx, Number(l.price), toneColor(c, l.tone), [4, 3], l.label);
    // 마지막 종가 점선 + 축 태그
    const last = visible.at(-1);
    if (last) {
      const ly = Math.round(y(last.c)) + 0.5;
      ctx.setLineDash([4, 3]);
      ctx.strokeStyle = c.ink2;
      ctx.beginPath();
      ctx.moveTo(0, ly);
      ctx.lineTo(plotW, ly);
      ctx.stroke();
      ctx.setLineDash([]);
      ctx.fillStyle = c.ink;
      ctx.fillRect(plotW + 2, ly - 8, AXIS_W - 4, 16);
      ctx.fillStyle = c.bg;
      ctx.textAlign = 'left';
      ctx.fillText(priceText(last.bar.close), plotW + 6, ly);
    }
    ctx.setLineDash([]);
    // 십자선(봉 세로선 + 포인터 가격 가로선과 축 태그)
    if (interactive && hover !== null && hover >= 0 && hover < visible.length) {
      const x = Math.round(hover * step + step / 2) + 0.5;
      ctx.strokeStyle = c.ink3;
      ctx.setLineDash([3, 3]);
      ctx.beginPath();
      ctx.moveTo(x, 0);
      ctx.lineTo(x, priceH + DATE_H + volH);
      ctx.stroke();
      if (pointerY !== null && pointerY >= 0 && pointerY <= priceH) {
        const py = Math.round(pointerY) + 0.5;
        ctx.beginPath();
        ctx.moveTo(0, py);
        ctx.lineTo(plotW, py);
        ctx.stroke();
        ctx.setLineDash([]);
        ctx.fillStyle = c.ink2;
        ctx.fillRect(plotW + 2, py - 8, AXIS_W - 4, 16);
        ctx.fillStyle = c.bg;
        ctx.textAlign = 'left';
        ctx.fillText(fmt.format(priceAt(pointerY)), plotW + 6, py);
      }
      ctx.setLineDash([]);
    }
  }

  $effect(() => {
    // 그림에 쓰는 값이 바뀔 때마다 한 번 그린다.
    void [visible, levels, marks, width, height, hover, pointerY, range, overlays, show.ma, show.bollinger, show.profile, show.swings, show.range];
    draw();
  });

  onMount(() => {
    const ro = new ResizeObserver((entries) => {
      width = Math.floor(entries[0].contentRect.width);
    });
    ro.observe(host);
    // 휠 확대와 가로 터치 이동은 기본 동작(페이지 스크롤)을 막아야 해서 수동(passive 아님)으로 건다.
    // 터치는 Touch Events 로만 다룬다(포인터 이벤트는 마우스·펜) — 방향 판정 전에는 기본 동작을 막지 않아 세로 스크롤이 산다.
    const opts = { passive: false } as const;
    const touched = () => (lastTouchAt = performance.now());
    host.addEventListener('touchstart', touched, { passive: true });
    host.addEventListener('contextmenu', oncontextmenu);
    canvas.addEventListener('wheel', onwheel, opts);
    canvas.addEventListener('touchstart', ontouchstart, opts);
    canvas.addEventListener('touchmove', ontouchmove, opts);
    canvas.addEventListener('touchend', ontouchend, opts);
    canvas.addEventListener('touchcancel', ontouchcancel);
    // iOS Safari 의 페이지 확대 제스처(핀치) — 차트 위에서는 차트 확대로만 쓴다.
    const nogesture = (e: Event) => e.preventDefault();
    canvas.addEventListener('gesturestart', nogesture, opts);
    // 손가락으로 띄운 십자선은 차트 바깥을 누르면 닫는다.
    const outside = (e: PointerEvent) => {
      if (touchHover && !host.contains(e.target as Node)) clearHover();
    };
    document.addEventListener('pointerdown', outside, true);
    return () => {
      ro.disconnect();
      host.removeEventListener('touchstart', touched);
      host.removeEventListener('contextmenu', oncontextmenu);
      canvas.removeEventListener('wheel', onwheel);
      canvas.removeEventListener('touchstart', ontouchstart);
      canvas.removeEventListener('touchmove', ontouchmove);
      canvas.removeEventListener('touchend', ontouchend);
      canvas.removeEventListener('touchcancel', ontouchcancel);
      canvas.removeEventListener('gesturestart', nogesture);
      document.removeEventListener('pointerdown', outside, true);
      if (press) clearTimeout(press);
    };
  });

  // ── 상호작용 ──
  let drag: { x: number; end: number; moved: boolean } | null = null;
  /** 십자선이 손가락으로 띄워졌는가(바깥 누름으로 닫기 · 마우스 떠남으로는 닫지 않기). */
  let touchHover = false;

  function indexAt(clientX: number): number | null {
    const r = canvas.getBoundingClientRect();
    const x = clientX - r.left;
    if (x < 0 || x > plotW || step <= 0) return null;
    return Math.min(visible.length - 1, Math.floor(x / step));
  }

  function point(clientX: number, clientY: number) {
    const r = canvas.getBoundingClientRect();
    pointerX = clientX - r.left;
    pointerY = clientY - r.top;
    hover = indexAt(clientX);
  }

  function clearHover() {
    hover = null;
    pointerY = null;
    touchHover = false;
  }

  function markAt(clientX: number) {
    if (!onmark) return;
    const i = indexAt(clientX);
    if (i === null) return;
    const hit = marks.find((m) => m.date === visible[i]?.bar.date);
    if (hit) onmark(hit.id);
  }

  /** 지금 창(소수) — 제스처는 시작 때의 창을 고정해 두고 그 기준으로 계산한다(누적 반올림 없음). */
  function currentWindow() {
    const total = plot.length;
    const s = Math.max(Math.min(10, total), Math.min(total, span));
    const e = Number.isFinite(end) ? Math.min(total, Math.max(s, end)) : total;
    return { from: e - s, to: e };
  }

  /** 새 창을 전체 봉 안으로 자르고, 오른쪽 끝에 닿으면 "최근 따라가기"(end = ∞)로 둔다. */
  function setWindow(nextEnd: number, nextSpan = span) {
    const total = plot.length;
    const s = Math.max(Math.min(10, total), Math.min(total, nextSpan));
    const e = Math.min(total, Math.max(s, nextEnd));
    span = s;
    end = e >= total - 0.5 ? Number.POSITIVE_INFINITY : e;
  }

  function onpointerdown(e: PointerEvent) {
    if (!interactive || e.pointerType === 'touch' || e.button !== 0) return;
    drag = { x: e.clientX, end: currentWindow().to, moved: false };
    canvas.setPointerCapture(e.pointerId);
  }

  function onpointermove(e: PointerEvent) {
    if (!interactive || e.pointerType === 'touch') return;
    if (drag && step > 0) {
      if (Math.abs(e.clientX - drag.x) > 3) drag.moved = true;
      if (drag.moved) setWindow(panEnd(drag.end, e.clientX - drag.x, step));
    }
    point(e.clientX, e.clientY);
    if (onlevel) {
      const r = canvas.getBoundingClientRect();
      const py = e.clientY - r.top;
      const near = levels.find((l) => Math.abs(y(Number(l.price)) - py) <= 4)?.key ?? null;
      if (near !== hoverLevel) {
        hoverLevel = near;
        onlevel(near);
      }
    }
  }

  function onpointerup(e: PointerEvent) {
    if (e.pointerType === 'touch') return;
    const wasDrag = drag?.moved ?? false;
    drag = null;
    if (!wasDrag) markAt(e.clientX);
  }

  function onwheel(e: WheelEvent) {
    if (!interactive || plot.length === 0) return;
    e.preventDefault();
    const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? 400 : 1;
    const dx = e.deltaX * unit;
    const dy = e.deltaY * unit;
    const w = currentWindow();
    if (Math.abs(dx) > Math.abs(dy)) {
      // 트랙패드 가로 쓸기 = 이동(오른쪽으로 쓸면 최근 쪽) — 소수 봉으로 누적.
      if (step > 0) setWindow(w.to + dx / step);
      return;
    }
    // 커서 아래 봉을 고정한 채 확대/축소(휠 한 칸 ≈ 16%).
    const z = zoomWindow(plot.length, w, fracAt(e.clientX), Math.exp(Math.max(-2, Math.min(2, dy * 0.0015))));
    setWindow(z.end, z.span);
  }

  // ── 터치 ──
  type TouchMode =
    | { kind: 'pending'; x: number; y: number; end: number }
    | { kind: 'pan'; x: number; end: number }
    | { kind: 'inspect' }
    | { kind: 'pinch'; dist: number; frac: number; from: number; to: number; span: number }
    | { kind: 'scroll' }
    | { kind: 'done' };
  let touchMode: TouchMode | null = null;
  let press: ReturnType<typeof setTimeout> | null = null;
  let lastTap: { t: number; x: number; y: number } | null = null;
  const LONG_PRESS_MS = 350;

  function fracAt(clientX: number): number {
    const r = canvas.getBoundingClientRect();
    return plotW > 0 ? (clientX - r.left) / plotW : 0.5;
  }

  function cancelPress() {
    if (press) {
      clearTimeout(press);
      press = null;
    }
  }

  function startPinch(e: TouchEvent) {
    const [a, b] = [e.touches[0], e.touches[1]];
    const w = currentWindow();
    cancelPress();
    clearHover();
    touchMode = {
      kind: 'pinch',
      dist: Math.max(1, Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY)),
      frac: fracAt((a.clientX + b.clientX) / 2),
      from: w.from,
      to: w.to,
      span: w.to - w.from,
    };
  }

  function ontouchstart(e: TouchEvent) {
    if (!interactive || plot.length === 0) return;
    if (e.touches.length >= 2) {
      e.preventDefault();
      startPinch(e);
      return;
    }
    const t = e.touches[0];
    touchMode = { kind: 'pending', x: t.clientX, y: t.clientY, end: currentWindow().to };
    cancelPress();
    press = setTimeout(() => {
      press = null;
      if (touchMode?.kind !== 'pending') return;
      // 길게 누르기 = 십자선을 띄우고 손가락을 따라가게(이때부터 스크롤·이동 없음).
      touchMode = { kind: 'inspect' };
      touchHover = true;
      point(t.clientX, t.clientY);
    }, LONG_PRESS_MS);
  }

  function ontouchmove(e: TouchEvent) {
    const m = touchMode;
    if (!interactive || !m) return;
    if (e.touches.length >= 2) {
      if (m.kind !== 'pinch') startPinch(e);
      e.preventDefault();
      const p = touchMode as Extract<TouchMode, { kind: 'pinch' }>;
      const [a, b] = [e.touches[0], e.touches[1]];
      const dist = Math.max(1, Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY));
      const z = zoomWindow(plot.length, { from: p.from, to: p.to }, p.frac, p.dist / dist, fracAt((a.clientX + b.clientX) / 2));
      setWindow(z.end, z.span);
      return;
    }
    const t = e.touches[0];
    switch (m.kind) {
      case 'pending': {
        const axis = gestureAxis(t.clientX - m.x, t.clientY - m.y);
        if (axis === 'pending') return;
        cancelPress();
        if (axis === 'y') {
          // 세로 = 페이지 스크롤에 양보(기본 동작을 막지 않는다).
          touchMode = { kind: 'scroll' };
          return;
        }
        e.preventDefault();
        clearHover();
        touchMode = { kind: 'pan', x: m.x, end: m.end };
        setWindow(panEnd(m.end, t.clientX - m.x, step));
        return;
      }
      case 'pan':
        e.preventDefault();
        setWindow(panEnd(m.end, t.clientX - m.x, step));
        return;
      case 'inspect':
        e.preventDefault();
        point(t.clientX, t.clientY);
        return;
      case 'pinch':
      case 'scroll':
      case 'done':
        if (m.kind !== 'scroll') e.preventDefault();
        return;
    }
  }

  function ontouchend(e: TouchEvent) {
    const m = touchMode;
    cancelPress();
    if (!interactive || !m) return;
    if (e.touches.length > 0) {
      // 핀치에서 한 손가락만 뗐다 — 남은 손가락으로 튀지 않게 다 뗄 때까지 무시.
      touchMode = { kind: 'done' };
      return;
    }
    touchMode = null;
    if (m.kind !== 'pending' && m.kind !== 'inspect') return;
    // 탭(또는 길게 누른 뒤 뗌) — 뒤따르는 합성 마우스 이벤트·확대를 막는다.
    e.preventDefault();
    const t = e.changedTouches[0];
    if (m.kind === 'pending') {
      const now = performance.now();
      if (lastTap && now - lastTap.t < 320 && Math.hypot(t.clientX - lastTap.x, t.clientY - lastTap.y) < 30) {
        lastTap = null;
        reset();
        clearHover();
        return;
      }
      lastTap = { t: now, x: t.clientX, y: t.clientY };
      touchHover = true;
      point(t.clientX, t.clientY);
      markAt(t.clientX);
    }
  }

  function ontouchcancel() {
    cancelPress();
    touchMode = null;
  }

  function reset() {
    end = Number.POSITIVE_INFINITY;
    span = initialSpan;
  }

  // 손가락 길게 누르기의 메뉴(복사·찾아보기·이미지 저장)는 띄우지 않는다 — 마우스 오른쪽 단추 메뉴는 그대로.
  let lastTouchAt = -Infinity;
  function oncontextmenu(e: MouseEvent) {
    if (performance.now() - lastTouchAt < 1500) e.preventDefault();
  }

  // 봉이 기간보다 짧아 "전체"와 같아지는 단추는 뺀다(60봉 미니 차트에 같은 단추 넷을 두지 않게). "전체"만 남으면 줄을 숨긴다.
  const periodSpans = $derived(new Map(periodsFor(bars).map((p) => [p, periodSpan(bars, p)] as const)));
  const periods = $derived.by<Period[]>(() => {
    const out = [...periodSpans].filter(([p, n], i, all) => p === 'ALL' || (n < bars.length && all.findIndex(([, m]) => m === n) === i)).map(([p]) => p);
    return out.length > 1 ? out : [];
  });
  const activePeriod = $derived.by<Period | null>(() => {
    if (view.to !== plot.length) return null;
    const w = view.to - view.from;
    for (const p of periods) {
      const n = clampWindow(plot.length, plot.length, periodSpans.get(p) ?? 0);
      if (n.to - n.from === w) return p;
    }
    return null;
  });

  function choosePeriod(p: Period) {
    span = periodSpans.get(p) ?? plot.length;
    end = Number.POSITIVE_INFINITY;
    clearHover();
  }

  const hoveredIndex = $derived(hover !== null && visible[hover] ? view.from + hover : null);
  const lastIndex = $derived(plot.length ? plot.length - 1 : null);
  const shownIndex = $derived(hoveredIndex ?? lastIndex);
  const shown = $derived(shownIndex !== null ? (plot[shownIndex]?.bar ?? null) : null);
  const change = $derived(shownIndex !== null && overlays?.change_pct.length === plot.length ? (overlays.change_pct[shownIndex] ?? null) : null);
  const vol = new Intl.NumberFormat('en-US');

  function pctText(v: number | null): string {
    if (v === null) return '—';
    return `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(2)}%`;
  }

  const tipLeft = $derived(pointerX > plotW / 2);
</script>

<div class="chart" class:interactive bind:this={host} data-view-from={view.from} data-view-to={view.to} data-bars={plot.length}>
  {#if interactive}
    {#if periods.length}
      <div class="periods" role="group" aria-label="보이는 기간">
        {#each periods as p (p)}
          <button type="button" class="pd" class:on={activePeriod === p} aria-pressed={activePeriod === p} onclick={() => choosePeriod(p)}>{PERIOD_LABEL[p]}</button>
        {/each}
      </div>
    {/if}
    <p class="readout tnum" aria-live="off">
      {#if shown}
        <span class="d">{barLabel(shown)}{hoveredIndex === null ? ' · 마지막 봉' : ''}</span>
        <span>시 {priceText(shown.open)}</span><span>고 {priceText(shown.high)}</span><span>저 {priceText(shown.low)}</span><span>종 {priceText(shown.close)}</span>
        {#if overlays}<span class:up={(change ?? 0) > 0} class:down={(change ?? 0) < 0}>{pctText(change)}</span>{/if}
        <span>거래량 {vol.format(shown.volume)}</span>
        {#if shown.quality !== 'HEALTHY'}<span class="q">품질 이상</span>{/if}
      {/if}
    </p>
  {/if}
  <div class="plot" role="img" aria-label={label}>
    <canvas
      bind:this={canvas}
      style:height="{height}px"
      aria-hidden="true"
      {onpointerdown}
      {onpointermove}
      {onpointerup}
      onpointerleave={(e) => {
        if (e.pointerType !== 'mouse') return;
        hover = null;
        pointerY = null;
        if (hoverLevel !== null) {
          hoverLevel = null;
          onlevel?.(null);
        }
      }}
      ondblclick={() => {
        if (!interactive) return;
        reset();
        clearHover();
      }}
      class:interactive
    ></canvas>
    {#if interactive && hoveredIndex !== null && shown}
      <div class="float tnum" class:left={tipLeft} style:--x="{pointerX}px" aria-hidden="true">
        <b>{barLabel(shown)}</b>
        <span>시가 {priceText(shown.open)}</span>
        <span>고가 {priceText(shown.high)}</span>
        <span>저가 {priceText(shown.low)}</span>
        <span>종가 {priceText(shown.close)}{#if overlays} <i class:up={(change ?? 0) > 0} class:down={(change ?? 0) < 0}>{pctText(change)}</i>{/if}</span>
        <span>거래량 {vol.format(shown.volume)}</span>
      </div>
    {/if}
  </div>
</div>

<style>
  /* 차트·판독줄·기간 단추는 글자 선택·길게 누르기 메뉴 대상이 아니다(2026-09-28 폰 피드백). */
  .chart {
    display: grid;
    gap: 4px;
    min-width: 0;
    -webkit-user-select: none;
    user-select: none;
    -webkit-touch-callout: none;
    -webkit-tap-highlight-color: transparent;
  }

  .plot {
    position: relative;
  }

  /* 미니 차트 = 페이지 스크롤·확대는 그대로(두 번 탭 확대만 끔). 작업 차트 = 세로 스크롤만 브라우저에, 가로·핀치는 차트가. */
  canvas {
    display: block;
    width: 100%;
    touch-action: manipulation;
  }

  canvas.interactive {
    cursor: crosshair;
    touch-action: pan-y;
  }

  .periods {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }

  .pd {
    min-width: 44px;
    padding: 2px 8px;
    border: 1px solid transparent;
    border-radius: var(--r-chip);
    font-size: var(--fs-12);
    color: var(--ink3);
    transition: color var(--dur-hover) var(--ease);
  }

  .pd:hover {
    color: var(--ink);
  }

  .pd.on {
    color: var(--ink);
    border-color: var(--line2);
    background: var(--s2);
  }

  @media (pointer: coarse) {
    .pd {
      min-height: 40px;
      padding: 0 10px;
    }
  }

  .readout {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 12px;
    min-height: 20px;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .d {
    color: var(--ink);
  }

  .q {
    color: var(--warn);
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  .float {
    position: absolute;
    top: 8px;
    left: calc(var(--x) + 14px);
    display: grid;
    gap: 1px;
    padding: 6px 8px;
    background: var(--glass-strong);
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-12);
    color: var(--ink2);
    pointer-events: none;
    white-space: nowrap;
    z-index: 2;
  }

  .float.left {
    left: auto;
    right: calc(100% - var(--x) + 14px);
  }

  .float b {
    color: var(--ink);
    font-weight: 500;
  }

  .float i {
    margin-left: 6px;
    font-style: normal;
  }
</style>
