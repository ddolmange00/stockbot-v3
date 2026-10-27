<!-- 출처(부제 해독): RewampUI character-scramble-text — Made by Palak, https://github.com/palakonweb (palakonweb/Rewamp-UI 45e2460e, MIT CLI·"you own the code"), Svelte 5 로 다시 씀 -->
<script lang="ts">
  /**
   * 앱 시작 화면 — plan/UI.md §4.1 (D5). 시각은 탐색 시작(performance.now() 0) 기준이다.
   *   0ms 데스크와 같은 바탕(부팅 요청은 main.ts 에서 이미 병렬 시작) → 0–900ms "TERDIEN" 입자 수렴(ML-054: 육각 격자 샘플,
   *   스프링, 속도 = 색) → 600–1,500ms 부제 1회 해독(RW-SCRAMBLE: 글자당 50ms, 대문자·숫자만, 공백은 처음부터 공백)
   *   → 900–1,600ms 실제 점검 4줄(ML-073·019, 실패·지연은 호박색, 진행을 막지 않음)
   *   → 1,600–2,200ms 2겹 시차 커튼(ML-043)이 걷히며 본 화면 공개(서체 적용이 끝난 뒤, 최대 300ms 대기).
   * - 같은 날 재실행 = 문구만 0.4초 · 모션 줄이기 = 정적 문구 + 점검 줄 뒤 150ms 크로스페이드 · 아무 키·클릭 = 즉시 커튼
   *   (수정키 조합·기능키는 브라우저 몫이라 건너뛰지 않고 통과). 세 경우 모두 부제는 해독 없이 완성 문구.
   *   스크린리더에는 완성 문구만 읽힌다.
   * - 커튼은 transform 만 쓴다: 앞면을 올리면서 안쪽 내용을 같은 거리만큼 내려 clip-path inset 와 같은 닦임을 만든다.
   */
  import { onMount } from 'svelte';
  import markFontUrl from '@fontsource/jetbrains-mono/files/jetbrains-mono-latin-800-normal.woff2?url';
  import type { BootLine, SplashVariant } from './boot';
  import { stepParticles, stepsFor } from './particles';
  import { SCRAMBLE_STEP_MS, scrambleFrame } from './rewamp';

  let {
    lines,
    variant,
    onreveal,
    ondone,
  }: {
    lines: BootLine[];
    variant: SplashVariant;
    /** 커튼(또는 크로스페이드)이 시작되는 순간 — 가려 둔 셸을 이때 보이게 한다. */
    onreveal: () => void;
    ondone: () => void;
  } = $props();

  const SUBTITLE = 'STOCK TRADING DESK';
  /** 해독 중 무작위 글자를 바꾸는 간격(시간 기준). */
  const CHURN_MS = 40;
  const WORD = 'TERDIEN';
  const FAMILY = '"TERDIEN Mark", "JetBrains Mono", ui-monospace, monospace';
  const TARGET_POINTS = 1600;
  const BINS = 7;
  const EASE = 'cubic-bezier(0.22, 1, 0.36, 1)';

  /**
   * 점 색은 데스크 테마 토큰에서 — 멈춘 점 = 글자색(--ink), 빠른 점 = 브랜드 보라(--accent), 그 사이는 섞는다.
   * 라이트면 먹색 망점 글자 위로 보라 잔상이 안착하고, 다크면 밝은 회색 위로 같은 보라가 안착한다(시작화면 = 데스크와 같은 결).
   */
  let binColors: string[] = [];
  let guideColor = 'transparent';

  function rgbOf(value: string): [number, number, number] | null {
    const hex = value.trim().match(/^#([0-9a-f]{6})$/i);
    if (!hex) return null;
    const n = parseInt(hex[1], 16);
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
  }

  function readPalette() {
    const css = getComputedStyle(document.documentElement);
    const ink = rgbOf(css.getPropertyValue('--ink')) ?? [22, 22, 21];
    const accent = rgbOf(css.getPropertyValue('--pt')) ?? [217, 119, 87]; // 브랜드 클레이(규약 ①, 2026-10-12 보라 폐기)
    const ink3 = rgbOf(css.getPropertyValue('--ink3')) ?? [107, 106, 101];
    binColors = Array.from({ length: BINS }, (_, b) => {
      const t = b / (BINS - 1);
      const mix = ink.map((v, i) => Math.round(v + (accent[i] - v) * t));
      return `rgb(${mix[0]} ${mix[1]} ${mix[2]})`;
    });
    guideColor = `rgb(${ink3[0]} ${ink3[1]} ${ink3[2]} / 0.28)`;
  }

  const T = {
    full: { sub: 600, boot: 900, bootStep: 170, curtain: 1600, lift: 360, stagger: 100 },
    short: { sub: 0, boot: -1, bootStep: 0, curtain: 250, lift: 120, stagger: 30 },
    reduced: { sub: 0, boot: 0, bootStep: 0, curtain: 900, lift: 150, stagger: 0 },
    'reduced-short': { sub: 0, boot: -1, bootStep: 0, curtain: 250, lift: 150, stagger: 0 },
  } as const;

  let root = $state<HTMLElement | null>(null);
  let face = $state<HTMLElement | null>(null);
  let faceInner = $state<HTMLElement | null>(null);
  let back = $state<HTMLElement | null>(null);
  let canvas = $state<HTMLCanvasElement | null>(null);

  let subOn = $state(false);
  let subText = $state(SUBTITLE);
  let shown = $state(0);
  let leaving = $state(false);
  let markBottom = $state(0);
  /** 셸 서체가 적용됐는지 — 그 전에는 건너뛰기 안내를 감춘다(시스템 서체로 그렸다 바뀌며 가로로 밀리지 않게, 2026-10-11 perf-gate). */
  let fontsReady = $state(false);

  const reduced = $derived(variant === 'reduced' || variant === 'reduced-short');
  const bootVisible = $derived(variant === 'full' || variant === 'reduced');

  let timers: ReturnType<typeof setTimeout>[] = [];
  let raf = 0;
  let decodeRaf = 0;
  let fastExit = false;

  // 입자 상태(타입 배열).
  let W = 0;
  let H = 0;
  let n = 0;
  let dot = 2;
  let hx = new Float32Array(0);
  let hy = new Float32Array(0);
  let px = new Float32Array(0);
  let py = new Float32Array(0);
  let vx = new Float32Array(0);
  let vy = new Float32Array(0);
  let glyphTop = 0;
  let glyphBottom = 0;
  let ctx: CanvasRenderingContext2D | null = null;

  /** 탐색 시작 기준 `at` ms 에 실행(이미 지났으면 바로). 앱 코드가 늦게 떠도 전체 시간표는 2.2초 안에 끝난다. */
  function at(ms: number, fn: () => void) {
    timers.push(setTimeout(fn, Math.max(0, ms - performance.now())));
  }

  /**
   * 부제 1회 해독 — 확정 글자 수·무작위 글자가 바뀔 때만 글을 고치고, 다 풀리면 rAF 를 놓는다.
   * 시계는 시간표 기준(`from` = 탐색 시작 뒤 ms): 타이머가 늦게 불려도 600–1,500ms 창 안에서 끝난다.
   */
  function startDecode(from: number) {
    const started = from;
    let lastChurn = -1;
    let lastFixed = -1;
    const frame = (now: number) => {
      const elapsed = Math.max(0, now - started);
      const churn = Math.floor(elapsed / CHURN_MS);
      const fixed = Math.floor(elapsed / SCRAMBLE_STEP_MS);
      if (churn !== lastChurn || fixed !== lastFixed) {
        lastChurn = churn;
        lastFixed = fixed;
        const f = scrambleFrame(SUBTITLE, elapsed, Math.random);
        subText = f.text;
        if (f.done) {
          decodeRaf = 0;
          return;
        }
      }
      decodeRaf = requestAnimationFrame(frame);
    };
    subText = scrambleFrame(SUBTITLE, Math.max(0, performance.now() - started), Math.random).text;
    decodeRaf = requestAnimationFrame(frame);
  }

  function finishDecode() {
    if (decodeRaf) cancelAnimationFrame(decodeRaf);
    decodeRaf = 0;
    subText = SUBTITLE;
  }

  async function loadMarkFont(): Promise<void> {
    try {
      const fontFace = new FontFace('TERDIEN Mark', `url(${markFontUrl}) format("woff2")`, { weight: '800' });
      document.fonts.add(fontFace);
      await Promise.race([fontFace.load(), new Promise((r) => setTimeout(r, 450))]);
    } catch (e) {
      // 글꼴을 못 읽으면 시스템 고정폭으로 그린다(연출만 달라지고 진행은 막지 않음).
      console.warn('[desk] 스플래시 문구 글꼴을 읽지 못해 시스템 글꼴로 그림', e);
    }
  }

  function size() {
    if (!canvas) return;
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    W = Math.max(320, window.innerWidth);
    H = Math.max(320, window.innerHeight);
    canvas.width = Math.round(W * dpr);
    canvas.height = Math.round(H * dpr);
    canvas.style.width = `${W}px`;
    canvas.style.height = `${H}px`;
    ctx = canvas.getContext('2d');
    ctx?.setTransform(dpr, 0, 0, dpr, 0, 0);
  }

  /** 문구를 오프스크린 캔버스(글자 상자 크기)에 그려 육각 격자로 샘플한다. */
  function sample() {
    const probe = document.createElement('canvas').getContext('2d');
    if (!probe) return;
    probe.font = `800 100px ${FAMILY}`;
    const w100 = probe.measureText(WORD).width || 360;
    const fs = Math.min((100 * Math.min(W * 0.66, 920)) / w100, H * 0.24);
    const tw = Math.ceil((w100 * fs) / 100) + 8;
    const th = Math.ceil(fs * 1.2);
    const off = document.createElement('canvas');
    off.width = tw;
    off.height = th;
    const c = off.getContext('2d', { willReadFrequently: true });
    if (!c) return;
    c.font = `800 ${fs}px ${FAMILY}`;
    c.textAlign = 'center';
    c.textBaseline = 'middle';
    c.fillStyle = '#fff';
    c.fillText(WORD, tw / 2, th / 2);
    const data = c.getImageData(0, 0, tw, th).data;
    let area = 0;
    for (let i = 3; i < data.length; i += 16) if (data[i] > 128) area++;
    area *= 4;
    const pitch = Math.max(2.2, Math.sqrt(area / TARGET_POINTS));
    dot = Math.max(1.6, pitch * 0.62);
    const ox = W / 2 - tw / 2;
    const oy = H * 0.4 - th / 2;
    glyphTop = oy + th * 0.14;
    glyphBottom = oy + th * 0.86;
    const pts: number[] = [];
    let row = 0;
    for (let y = pitch / 2; y < th; y += pitch * 0.866, row++) {
      for (let x = row % 2 ? pitch / 2 : 0; x < tw; x += pitch) {
        if (data[((y | 0) * tw + (x | 0)) * 4 + 3] > 128) pts.push(ox + x, oy + y);
      }
    }
    n = pts.length / 2;
    hx = new Float32Array(n);
    hy = new Float32Array(n);
    px = new Float32Array(n);
    py = new Float32Array(n);
    vx = new Float32Array(n);
    vy = new Float32Array(n);
    const cx = W / 2;
    const cy = H * 0.42;
    const R = Math.max(W, H) * 0.62;
    for (let i = 0; i < n; i++) {
      hx[i] = pts[2 * i];
      hy[i] = pts[2 * i + 1];
      const a = Math.random() * Math.PI * 2;
      const rr = R * (0.75 + Math.random() * 0.45);
      px[i] = cx + Math.cos(a) * rr;
      py[i] = cy + Math.sin(a) * rr * 0.6;
    }
    markBottom = oy + th;
  }

  function settle() {
    px.set(hx);
    py.set(hy);
    vx.fill(0);
    vy.fill(0);
  }

  function draw() {
    if (!ctx) return;
    ctx.clearRect(0, 0, W, H);
    // 활자 견본처럼 대문자 높이·기준선 안내선
    ctx.strokeStyle = guideColor;
    ctx.setLineDash([3, 5]);
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(W * 0.08, glyphTop);
    ctx.lineTo(W * 0.92, glyphTop);
    ctx.moveTo(W * 0.08, glyphBottom);
    ctx.lineTo(W * 0.92, glyphBottom);
    ctx.stroke();
    ctx.setLineDash([]);
    const bins: number[][] = Array.from({ length: BINS }, () => []);
    for (let i = 0; i < n; i++) {
      const sp = Math.sqrt(vx[i] * vx[i] + vy[i] * vy[i]);
      bins[Math.min(BINS - 1, (sp * 0.9) | 0)].push(i);
    }
    const g = dot * 2.6;
    ctx.globalAlpha = 0.1;
    for (let b = 0; b < BINS; b++) {
      const list = bins[b];
      if (!list.length) continue;
      ctx.fillStyle = binColors[b];
      ctx.beginPath();
      for (const i of list) ctx.rect(px[i] - g / 2, py[i] - g / 2, g, g);
      ctx.fill();
    }
    ctx.globalAlpha = 1;
    for (let b = 0; b < BINS; b++) {
      const list = bins[b];
      if (!list.length) continue;
      ctx.fillStyle = binColors[b];
      ctx.beginPath();
      for (const i of list) ctx.rect(px[i] - dot / 2, py[i] - dot / 2, dot, dot);
      ctx.fill();
    }
  }

  /** 수렴 — 고정 걸음(1/120초) 적분이라 화면 주사율과 무관하게 같은 시간에 안착한다(상한 1.3초, 넘으면 제자리로). */
  function animate(started: number) {
    let last = started;
    let carry = 0;
    let moving = n;
    const frame = (now: number) => {
      const s = stepsFor(carry, now - last);
      carry = s.carry;
      last = now;
      for (let k = 0; k < s.steps; k++) moving = stepParticles(n, hx, hy, px, py, vx, vy);
      if (moving > n * 0.01 && now - started < 1300) {
        draw();
        raf = requestAnimationFrame(frame);
      } else {
        raf = 0;
        settle();
        draw();
      }
    };
    raf = requestAnimationFrame(frame);
  }

  function reveal() {
    const t = T[variant];
    onreveal();
    if (reduced || !face || !faceInner || !back) {
      const anim = root?.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 150, easing: 'linear', fill: 'forwards' });
      if (anim) anim.finished.then(ondone, ondone);
      else ondone();
      return;
    }
    const lift = fastExit ? Math.min(220, t.lift) : t.lift;
    const stagger = fastExit ? Math.min(60, t.stagger) : t.stagger;
    const opts: KeyframeAnimationOptions = { duration: lift, easing: EASE, fill: 'forwards' };
    face.animate([{ transform: 'translate3d(0,0,0)' }, { transform: 'translate3d(0,-100%,0)' }], opts);
    faceInner.animate([{ transform: 'translate3d(0,0,0)' }, { transform: 'translate3d(0,100%,0)' }], opts);
    const last = back.animate([{ transform: 'translate3d(0,0,0)' }, { transform: 'translate3d(0,-100%,0)' }], {
      ...opts,
      delay: stagger,
    });
    last.finished.then(ondone, ondone);
  }

  function leave(fast: boolean) {
    if (fast) fastExit = true;
    if (leaving) return;
    leaving = true;
    for (const t of timers) clearTimeout(t);
    timers = [];
    finishDecode();
    subOn = true;
    if (fast) {
      reveal();
      return;
    }
    // 시간표로 걷을 때는 가려진 셸의 서체 적용이 끝난 뒤 연다(공개 뒤 글자 교체로 배치가 움직이지 않게, 최대 300ms).
    Promise.race([document.fonts.ready, new Promise((r) => setTimeout(r, 300))]).then(reveal, reveal);
  }

  /** 수정키 조합·기능키(F5 새로고침 등)·수정키 단독은 브라우저 몫 — 건너뛰지 않고 그대로 통과시킨다. */
  function passThrough(event: KeyboardEvent): boolean {
    return (
      event.ctrlKey ||
      event.metaKey ||
      event.altKey ||
      /^F\d{1,2}$/.test(event.key) ||
      ['Shift', 'Control', 'Alt', 'Meta', 'CapsLock', 'Fn', 'OS'].includes(event.key)
    );
  }

  function skip(event: Event) {
    if (event instanceof KeyboardEvent && passThrough(event)) return;
    event.stopPropagation();
    if (event.type === 'keydown') event.preventDefault();
    leave(true);
  }

  onMount(() => {
    readPalette();
    const t = T[variant];
    let alive = true;
    const onResize = () => {
      if (raf) return;
      size();
      sample();
      settle();
      draw();
    };
    window.addEventListener('keydown', skip, { capture: true });
    window.addEventListener('pointerdown', skip, { capture: true });
    window.addEventListener('resize', onResize);
    // 서체가 늦으면(300ms) 안내는 시스템 서체로라도 보인다 — 걷기(leave)와 같은 경주.
    void Promise.race([document.fonts.ready, new Promise((r) => setTimeout(r, 300))]).then(() => {
      if (alive) fontsReady = true;
    });

    loadMarkFont().then(() => {
      if (!alive) return;
      size();
      sample();
      if (variant === 'full') {
        animate(performance.now());
      } else {
        settle();
        draw();
      }
    });

    if (variant === 'full') {
      at(t.sub, () => {
        subOn = true;
        startDecode(t.sub);
      });
    } else {
      subOn = true;
    }
    if (t.boot >= 0) {
      for (let i = 0; i < 4; i++) at(t.boot + i * t.bootStep, () => (shown = Math.max(shown, i + 1)));
    }
    at(t.curtain, () => leave(false));

    return () => {
      alive = false;
      cancelAnimationFrame(raf);
      if (decodeRaf) cancelAnimationFrame(decodeRaf);
      for (const x of timers) clearTimeout(x);
      window.removeEventListener('keydown', skip, { capture: true });
      window.removeEventListener('pointerdown', skip, { capture: true });
      window.removeEventListener('resize', onResize);
    };
  });

  function mark(line: BootLine): string {
    if (leaving && line.tone === 'pending') return '⚠';
    return { ok: '✓', warn: '⚠', pending: '…', gap: '◌' }[line.tone];
  }
</script>

<section class="splash" bind:this={root} aria-label="TERDIEN 시작 점검">
  <div class="back" bind:this={back}></div>
  <div class="face" bind:this={face}>
    <div class="face-inner" bind:this={faceInner}>
      <canvas bind:this={canvas} aria-hidden="true"></canvas>
      <div class="text" style:top="{markBottom ? markBottom + 12 : 0}px" class:placed={markBottom > 0}>
        <p class="sub" class:on={subOn}>
          <span class="visually-hidden">{SUBTITLE}</span>
          <span aria-hidden="true">{subText}</span>
        </p>
        {#if bootVisible}
          <ol class="boot" aria-live="polite">
            {#each lines as line, i (line.id)}
              {@const tone = leaving && line.tone === 'pending' ? 'warn' : line.tone}
              <li class="line tone-{tone}" class:on={i < shown} title="{line.label} · {line.text}">
                <span class="mk" aria-hidden="true">{mark(line)}</span>
                <span class="lbl">{line.label}</span>
                <span class="val">{leaving && line.tone === 'pending' ? '응답 대기 — 계속 진행' : line.text}</span>
              </li>
            {/each}
          </ol>
        {/if}
      </div>
      <p class="hint" class:ready={fontsReady}>아무 키나 누르면 건너뜁니다</p>
    </div>
  </div>
</section>

<style>
  .splash {
    position: fixed;
    inset: var(--vv-top) 0 calc(0px - var(--vv-bottom));
    z-index: var(--z-splash);
    overflow: hidden;
  }

  .back,
  .face,
  .face-inner {
    position: absolute;
    inset: 0;
  }

  .back {
    background: var(--splash-curtain);
  }

  .face {
    overflow: hidden;
    background: var(--splash-bg);
  }

  canvas {
    position: absolute;
    left: 0;
    top: 0;
    display: block;
  }

  .text {
    position: absolute;
    left: 50%;
    translate: -50% 0;
    width: min(680px, calc(100vw - 32px));
    display: grid;
    justify-items: center;
    gap: 20px;
    visibility: hidden;
  }

  .text.placed {
    visibility: visible;
  }

  .sub {
    font: 500 clamp(12px, 1.3vw, 15px) / 1 var(--f-mono);
    letter-spacing: 0.52em;
    padding-left: 0.52em;
    color: var(--ink2);
    opacity: 0;
    transition: opacity 0.2s ease-out;
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }

  .sub.on {
    opacity: 1;
  }

  .boot {
    width: 100%;
    display: grid;
    gap: 2px;
    font: 400 var(--fs-13) / 1.7 var(--f-mono);
    color: var(--ink3);
  }

  .line {
    display: flex;
    gap: 10px;
    min-width: 0;
    opacity: 0;
    transition: opacity 0.18s ease-out;
  }

  .line.on {
    opacity: 1;
  }

  .mk {
    flex: none;
    width: 1.2em;
    text-align: center;
  }

  .lbl {
    flex: none;
    color: var(--ink2);
  }

  .val {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .tone-ok .mk {
    color: var(--ok);
  }

  .tone-warn .mk,
  .tone-warn .val {
    color: var(--ink);
  }

  .tone-pending .mk {
    color: var(--ink3);
  }

  .tone-gap .val {
    color: var(--ink2);
  }

  .tone-gap .mk {
    color: var(--ink3);
  }

  .hint {
    position: absolute;
    left: 0;
    right: 0;
    bottom: max(20px, env(safe-area-inset-bottom, 0px));
    text-align: center;
    font-size: var(--fs-12);
    color: var(--ink3);
    visibility: hidden;
  }

  .hint.ready {
    visibility: visible;
  }

  @media (max-width: 760px) {
    .line {
      white-space: normal;
      flex-wrap: wrap;
    }

    .val {
      flex-basis: 100%;
      padding-left: calc(1.2em + 10px);
    }
  }
</style>
