<!-- 출처(속도 결합): RewampUI velocity-marquee-text — Made by Palak, https://github.com/palakonweb (palakonweb/Rewamp-UI 45e2460e, MIT CLI·"you own the code"), Svelte 5 + WAAPI 로 다시 씀 -->
<script lang="ts">
  import { say } from '../glossary';
  /**
   * T3 지수 테이프 — plan/UI.md §4.2. ui.index_strip.v1 의 테이프 7항목(§14 TAPE_KEYS, 이 순서)의 한 줄 요약(값·등락, 한국 관례 색).
   * - 상태(LIVE·STALE·CLOSE·MISSING)는 서버 판정 그대로. 일봉 종가(trade_date)는 시각 대신 거래일을 칩에 적는다.
   * - 야간선물의 등락은 등락 기준(change_basis)이 있을 때만 싣고, 없으면 "등락 —" + 사유.
   * - 칸을 넘칠 때만 흐른다(기본 36px/s). 흐름은 Web Animations(transform 하나) — 정속 흐름 중 JS 실행 0.
   * - 테이프 위 휠·드래그 = 그 속도·방향으로 감아 보기(최대 6배, 역방향 가능). 손을 떼면 스프링(강성 400·감쇠 50,
   *   튐 없음)으로 기본 흐름에 복귀하고, 마우스가 테이프 위에 있으면 정지로 복귀한다. 복귀가 끝나면 rAF 를 놓는다.
   * - 4px 이상 끈 누름은 클릭으로 치지 않는다. touch-action: pan-y(세로 스크롤은 브라우저, 가로 끌기는 테이프).
   * - 화면 밖·숨은 탭·팝오버 열림 = 일시정지. 모션 줄이기 = 흐름·가속 없이 손으로 가로 스크롤.
   * - 값이 바뀐 항목만 600ms 배경 플래시. null 값은 "—" + blank_reason. STALE = §4.6 호박 칩(as-of 또는 거래일),
   *   CLOSE·MISSING = 상태 원문 칩. 색·화살표와 등락 글자는 같은 필드(change_pct)를 기준으로 한다.
   */
  import { untrack } from 'svelte';
  import { TAPE_KEYS, changeShown, type IndexItem } from '../data/contracts';
  import { desk, retryTopic } from '../data/client.svelte';
  import { describeError } from '../data/protocol';
  import { direction, kstStamp, level, pct, tradeDay } from '../format';
  import ErrorState from '../widgets/state/ErrorState.svelte';
  import Skeleton from '../widgets/state/Skeleton.svelte';
  import StaleChip from '../widgets/state/StaleChip.svelte';
  import { overlays } from './overlay.svelte';
  import { prefs } from './prefs.svelte';
  import { clampRate, dragRate, springSettled, springStep, wheelImpulse, type SpringState } from './rewamp';
  import { tip } from './tooltip.svelte';

  const SPEED_PX_PER_SEC = 36;
  const DRAG_THRESHOLD_PX = 4;
  /** 끈 채 멈춰 있으면(이 시간 동안 이동 없음) 흐름도 0 으로 잦아든다. */
  const DRAG_IDLE_MS = 60;
  /** 로딩 골격 = 테이프 항목 수만큼(같은 높이·모양). */
  const SKELETON_SLOTS = TAPE_KEYS;
  const KEYFRAMES: Keyframe[] = [{ transform: 'translate3d(0,0,0)' }, { transform: 'translate3d(-50%,0,0)' }];
  /** 흐름은 먼 바퀴에서 시작한다(위치는 같은 0) — 역방향 감기가 0초에 닿아 애니메이션이 끝나 버리지 않게. */
  const REWIND_LAPS = 10_000;

  const strip = $derived(desk.indexStrip);
  /** 테이프 7항목(가드가 §14 항목 12 가 모두 있음을 보장한다). */
  const items = $derived.by(() => {
    const all = strip.env?.data.items ?? [];
    return TAPE_KEYS.map((key) => all.find((it) => it.key === key)).filter((it): it is IndexItem => it !== undefined);
  });

  let viewport = $state<HTMLDivElement | null>(null);
  let track = $state<HTMLDivElement | null>(null);
  let run = $state<HTMLUListElement | null>(null);
  let overflowing = $state(false);
  let offscreen = $state(false);
  let docHidden = $state(document.hidden);
  let hovered = $state(false);
  let focusedWithin = $state(false);
  let dragging = $state(false);
  let osReduce = $state(window.matchMedia('(prefers-reduced-motion: reduce)').matches);
  const reduce = $derived(osReduce || prefs.reduceMotion);
  const popoverOpen = $derived(overlays.stack.some((e) => e.content.type === 'index'));
  const hold = $derived(offscreen || docHidden || popoverOpen);
  /** 스프링이 돌아갈 기본 배율: 마우스가 위에 있거나 키보드 포커스가 안에 있으면 정지(0), 아니면 기본 흐름(1). */
  const baseRate = $derived(hovered || focusedWithin ? 0 : 1);

  let anim = $state.raw<Animation | null>(null);
  let durationMs = 40_000;
  let spring: SpringState = { x: 1, v: 0 };
  let springRaf = 0;
  let lastFrame = 0;
  let lastMoveAt = 0;
  let press: { id: number; x0: number; x: number; t: number } | null = null;
  let swallowClick = false;

  // ─── 값이 바뀐 항목의 플래시 위상(a/b 교대) ───
  let flash = $state<Record<string, 'a' | 'b'>>({});
  let previous = new Map<string, number | null>();

  $effect(() => {
    const next = new Map<string, number | null>();
    const changed: Record<string, 'a' | 'b'> = {};
    let any = false;
    for (const it of items) {
      next.set(it.key, it.value);
      const before = previous.get(it.key);
      if (before !== undefined && before !== it.value && it.value !== null) {
        changed[it.key] = untrack(() => flash[it.key]) === 'a' ? 'b' : 'a';
        any = true;
      }
    }
    previous = next;
    if (any) flash = { ...untrack(() => flash), ...changed };
  });

  // ─── 흐름 배율 ───
  function applyRate(rate: number) {
    const a = untrack(() => anim);
    if (!a) return;
    if (typeof a.updatePlaybackRate === 'function') a.updatePlaybackRate(rate);
    else a.playbackRate = rate;
  }

  function stopSpring() {
    if (springRaf) cancelAnimationFrame(springRaf);
    springRaf = 0;
  }

  function frame(now: number) {
    const dt = Math.min(0.05, Math.max(0, (now - lastFrame) / 1000));
    lastFrame = now;
    const base = untrack(() => baseRate);
    if (untrack(() => dragging)) {
      // 끈 채 멈추면 흐름도 0 으로 잦아든다.
      if (now - lastMoveAt > DRAG_IDLE_MS) spring = springStep(spring, 0, dt);
      applyRate(spring.x);
      springRaf = requestAnimationFrame(frame);
      return;
    }
    spring = springStep(spring, base, dt);
    if (springSettled(spring, base)) {
      spring = { x: base, v: 0 };
      applyRate(base);
      springRaf = 0; // 기본 흐름에 안착 — 이후 흐름은 WAAPI 만(JS 0)
      return;
    }
    applyRate(spring.x);
    springRaf = requestAnimationFrame(frame);
  }

  function kick() {
    if (springRaf || !untrack(() => anim) || untrack(() => hold)) return;
    lastFrame = performance.now();
    springRaf = requestAnimationFrame(frame);
  }

  // ─── 흐름 애니메이션 생성·해제 ───
  $effect(() => {
    const t = track;
    if (!t || !overflowing || reduce) return;
    const a = t.animate(KEYFRAMES, { duration: durationMs, iterations: Infinity, easing: 'linear' });
    a.currentTime = REWIND_LAPS * durationMs;
    spring = { x: untrack(() => baseRate), v: 0 };
    a.playbackRate = spring.x;
    if (untrack(() => hold)) a.pause();
    anim = a;
    return () => {
      stopSpring();
      a.cancel();
      if (untrack(() => anim) === a) anim = null;
    };
  });

  // 화면 밖·숨은 탭·팝오버 = 일시정지(팝오버 앵커가 움직이지 않게 즉시).
  $effect(() => {
    const a = anim;
    if (!a) return;
    if (hold) {
      stopSpring();
      a.pause();
    } else {
      a.play();
      kick();
    }
  });

  // 마우스 올림·포커스 → 정지로, 떠나면 기본 흐름으로(스프링).
  $effect(() => {
    void baseRate;
    kick();
  });

  // ─── 크기·가시성 관찰 ───
  $effect(() => {
    const vp = viewport;
    const r = run;
    if (!vp || !r) return;
    const measure = () => {
      const runWidth = r.scrollWidth;
      overflowing = runWidth > vp.clientWidth;
      if (runWidth <= 0) return;
      // 한 바퀴(= 한 벌 폭)를 36px/s 로 도는 시간 — 폭이 바뀔 때마다 맞춰 정속을 지킨다.
      const next = Math.round((runWidth / SPEED_PX_PER_SEC) * 1000);
      if (next === durationMs) return;
      const a = untrack(() => anim);
      if (a) {
        // 시간 = 거리 ÷ 속도라 바퀴 안의 경과 시간을 그대로 두면 화면 위치(px)도 그대로다.
        const ct = typeof a.currentTime === 'number' ? a.currentTime : 0;
        const within = ((ct % durationMs) + durationMs) % durationMs;
        a.effect?.updateTiming({ duration: next });
        a.currentTime = REWIND_LAPS * next + within;
      }
      durationMs = next;
    };
    const ro = new ResizeObserver(measure);
    ro.observe(vp);
    ro.observe(r);
    const io = new IntersectionObserver((entries) => {
      offscreen = !entries[0]?.isIntersecting;
    });
    io.observe(vp);
    untrack(measure);
    return () => {
      ro.disconnect();
      io.disconnect();
    };
  });

  $effect(() => {
    const onVisibility = () => (docHidden = document.hidden);
    const mq = window.matchMedia('(prefers-reduced-motion: reduce)');
    const onMotion = () => (osReduce = mq.matches);
    document.addEventListener('visibilitychange', onVisibility);
    mq.addEventListener('change', onMotion);
    return () => {
      document.removeEventListener('visibilitychange', onVisibility);
      mq.removeEventListener('change', onMotion);
    };
  });

  // ─── 휠·드래그 = 감아 보기 ───
  function onWheel(event: WheelEvent) {
    if (!untrack(() => anim) || untrack(() => hold) || reduce) return;
    const scale = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? (viewport?.clientWidth ?? 400) : 1;
    const delta = (Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY) * scale;
    if (!delta) return;
    event.preventDefault();
    spring = { x: clampRate(spring.x + wheelImpulse(delta)), v: 0 };
    applyRate(spring.x);
    kick();
  }

  $effect(() => {
    const vp = viewport;
    if (!vp) return;
    // 휠 기본 동작(페이지 스크롤)을 막아야 하므로 passive 가 아닌 수신기로 단다.
    vp.addEventListener('wheel', onWheel, { passive: false });
    return () => vp.removeEventListener('wheel', onWheel);
  });

  function onPointerDown(event: PointerEvent) {
    if (event.button !== 0 || !anim || reduce) return;
    press = { id: event.pointerId, x0: event.clientX, x: event.clientX, t: event.timeStamp };
    swallowClick = false;
  }

  function onPointerMove(event: PointerEvent) {
    if (!press || event.pointerId !== press.id) return;
    if (!dragging && Math.abs(event.clientX - press.x0) >= DRAG_THRESHOLD_PX) {
      dragging = true;
      swallowClick = true;
      viewport?.setPointerCapture(event.pointerId);
      spring = { x: spring.x, v: 0 };
      lastMoveAt = performance.now();
      kick();
    }
    if (dragging) {
      const dt = Math.max(1, event.timeStamp - press.t);
      const target = dragRate(((event.clientX - press.x) / dt) * 1000, SPEED_PX_PER_SEC);
      spring = { x: spring.x + (target - spring.x) * 0.5, v: 0 };
      lastMoveAt = performance.now();
      applyRate(spring.x);
    }
    press.x = event.clientX;
    press.t = event.timeStamp;
  }

  function onPointerEnd(event: PointerEvent) {
    if (!press || event.pointerId !== press.id) return;
    if (dragging) {
      dragging = false;
      if (viewport?.hasPointerCapture(event.pointerId)) viewport.releasePointerCapture(event.pointerId);
      spring = { x: spring.x, v: 0 };
      kick();
    }
    press = null;
  }

  /** 끌기로 끝난 누름은 항목 클릭(P-08)으로 치지 않는다. */
  function onClickCapture(event: MouseEvent) {
    if (!swallowClick) return;
    swallowClick = false;
    event.preventDefault();
    event.stopPropagation();
  }

  function describe(it: IndexItem): string {
    const parts = [it.label];
    if (it.value !== null) parts.push(level(it.value));
    else parts.push(`값 없음${it.blank_reason ? ` — ${it.blank_reason}` : ''}`);
    if (!changeShown(it)) parts.push(`등락 없음 — ${it.blank_reason ?? '등락 기준 없음'}`);
    else if (it.change_pct !== null) parts.push(pct(it.change_pct));
    if (it.status !== 'LIVE') parts.push(it.status === 'STALE' && it.as_of ? `지연 as-of ${kstStamp(it.as_of)}` : say('status', it.status));
    if (it.trade_date) parts.push(`${it.trade_date} 일봉 종가`);
    return parts.join(' ');
  }

  /** 툴팁 = 거래일 · 등락 기준 · 사유(있는 것만). */
  function hint(it: IndexItem): string | null {
    const parts: string[] = [];
    if (it.trade_date) parts.push(`${it.trade_date} 일봉 종가`);
    if (it.change_basis) parts.push(`등락 기준: ${it.change_basis}`);
    if (it.blank_reason) parts.push(it.blank_reason);
    return parts.length ? parts.join(' · ') : null;
  }

  function open(event: MouseEvent, it: IndexItem) {
    overlays.open('popover', { type: 'index', key: it.key }, { anchor: event.currentTarget as HTMLElement });
  }
</script>

<div class="tape-wrap">
  {#if strip.env === null && (strip.kind === 'loading' || strip.kind === 'idle')}
    <!-- 로딩 골격 = 항목과 같은 높이·모양(§4.6). 데이터가 오면 같은 자리에 항목이 선다. -->
    <div class="tape-state skel" aria-hidden="true">
      {#each SKELETON_SLOTS as slot (slot)}
        <span class="sk-item"><Skeleton width="44px" height="12px" /><Skeleton width="64px" height="12px" /></span>
      {/each}
    </div>
  {:else if strip.env === null && strip.kind === 'error'}
    <div class="tape-state">
      <ErrorState error={strip.error} retryAt={strip.retryAt} onretry={() => retryTopic('indexStrip')} compact />
    </div>
  {:else}
    {#if strip.kind === 'error'}
      <button
        type="button"
        class="feed-err"
        onclick={() => retryTopic('indexStrip')}
        use:tip={`갱신 실패 — ${describeError(strip.error)}. 마지막 수신값을 흐리게 표시 중. 누르면 다시 시도`}
        aria-label="지수 테이프 갱신 실패 — 다시 시도"
      >
        <svg viewBox="0 0 12 12" width="12" height="12" aria-hidden="true"><path d="M6 1.5 11 10.5H1Z" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" /><path d="M6 5v2.4" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" /><circle cx="6" cy="8.9" r=".7" fill="currentColor" /></svg>
        갱신 실패
      </button>
    {/if}
    <div
      class="tape"
      class:flow={overflowing && !reduce}
      class:manual={reduce}
      class:grabbing={dragging}
      class:stale-feed={strip.kind === 'error'}
      bind:this={viewport}
      role="group"
      aria-label="지수 테이프 (ui.index_strip.v1) — 휠·드래그로 감아 보기"
      onpointerenter={(e) => {
        if (e.pointerType === 'mouse') hovered = true;
      }}
      onpointerleave={(e) => {
        if (e.pointerType === 'mouse') hovered = false;
      }}
      onpointerdown={onPointerDown}
      onpointermove={onPointerMove}
      onpointerup={onPointerEnd}
      onpointercancel={onPointerEnd}
      onclickcapture={onClickCapture}
      onfocusin={() => (focusedWithin = true)}
      onfocusout={(e) => {
        if (!viewport?.contains(e.relatedTarget as Node | null)) focusedWithin = false;
      }}
    >
      <div class="track" bind:this={track}>
        <ul class="run" bind:this={run}>
          {#each items as it (it.key)}
            {@render entry(it, false)}
          {/each}
        </ul>
        {#if overflowing && !reduce}
          <ul class="run" aria-hidden="true">
            {#each items as it (it.key)}
              {@render entry(it, true)}
            {/each}
          </ul>
        {/if}
      </div>
    </div>
  {/if}
</div>

{#snippet entry(it: IndexItem, clone: boolean)}
  <!-- 색·화살표와 글자가 같은 필드(change_pct)를 기준으로 한다 -->
  {@const dir = direction(it.change_pct)}
  <li>
    <button
      type="button"
      class="item"
      class:dim={it.status === 'STALE' || it.status === 'MISSING'}
      data-flash={flash[it.key]}
      aria-label={clone ? undefined : describe(it)}
      tabindex={clone ? -1 : undefined}
      onclick={(e) => open(e, it)}
      use:tip={hint(it)}
    >
      <span class="lbl">{it.label}</span>
      {#if it.value !== null}
        <span class="val tnum">{level(it.value)}</span>
      {:else}
        <span class="val none">—</span>
      {/if}
      {#if !changeShown(it)}
        <span class="chg none">등락 —</span>
      {:else if it.change_pct !== null}
        <span class="chg tnum {dir}">
          {#if dir === 'up'}<span aria-hidden="true">▲</span>{:else if dir === 'down'}<span aria-hidden="true">▼</span>{/if}{pct(it.change_pct)}
        </span>
      {/if}
      {#if it.status === 'LIVE'}
        <span class="live-dot" aria-hidden="true"></span>
      {:else if it.status === 'STALE'}
        <StaleChip asOf={it.as_of} tradeDate={it.trade_date} />
      {:else}
        <span class="st st-{it.status.toLowerCase()}">{it.status === 'CLOSE' ? '마감' : say('status', it.status)}{#if it.trade_date}{' '}{tradeDay(it.trade_date)}{/if}</span>
      {/if}
    </button>
  </li>
{/snippet}

<style>
  .tape-wrap {
    min-width: 0;
    height: 100%;
    display: flex;
    align-items: center;
  }

  .feed-err {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    margin-right: 4px;
    padding: 4px 6px;
    border-radius: var(--r-chip);
    font-size: var(--fs-12);
    color: var(--warn);
    background: var(--warn-soft);
    white-space: nowrap;
  }

  .tape-state {
    width: 100%;
    min-width: 0;
    padding: 0 8px;
  }

  .skel {
    display: flex;
    gap: 4px;
    overflow: hidden;
    padding: 0;
    -webkit-mask-image: linear-gradient(90deg, transparent, #000 24px, #000 calc(100% - 24px), transparent);
    mask-image: linear-gradient(90deg, transparent, #000 24px, #000 calc(100% - 24px), transparent);
  }

  .sk-item {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 8px;
    height: 30px;
    padding: 0 8px;
  }

  .tape {
    position: relative;
    width: 100%;
    min-width: 0;
    overflow: hidden;
    -webkit-mask-image: linear-gradient(90deg, transparent, #000 24px, #000 calc(100% - 24px), transparent);
    mask-image: linear-gradient(90deg, transparent, #000 24px, #000 calc(100% - 24px), transparent);
  }

  .tape.flow {
    touch-action: pan-y;
    cursor: grab;
    user-select: none;
  }

  .tape.grabbing {
    cursor: grabbing;
  }

  .tape.manual {
    overflow-x: auto;
    scrollbar-width: none;
  }

  .tape.manual::-webkit-scrollbar {
    display: none;
  }

  .track {
    display: flex;
    width: max-content;
  }

  .flow .track {
    will-change: transform;
  }

  .run {
    display: flex;
    align-items: center;
    gap: 4px;
    padding-right: 24px;
  }

  .item {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    height: 30px;
    white-space: nowrap;
    padding: 0 8px;
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink);
    transition: background var(--dur-hover) var(--ease);
  }

  .flow .item {
    cursor: inherit;
  }

  .item:hover {
    background: var(--s2);
  }

  .item.dim .val {
    color: var(--ink3);
  }

  .stale-feed .item .val {
    color: var(--ink2);
  }

  .item[data-flash='a'] {
    animation: flash-a var(--dur-flash) var(--ease);
  }

  .item[data-flash='b'] {
    animation: flash-b var(--dur-flash) var(--ease);
  }

  @keyframes flash-a {
    from {
      background: var(--accent-soft);
    }
  }

  @keyframes flash-b {
    from {
      background: var(--accent-soft);
    }
  }

  .lbl {
    color: var(--ink2);
  }

  .val {
    font-family: var(--f-mono);
    font-size: var(--fs-13);
    font-weight: 500;
  }

  .val.none {
    color: var(--ink3);
  }

  .chg {
    font-family: var(--f-mono);
    font-size: var(--fs-12);
  }

  .chg.up {
    color: var(--up);
  }

  .chg.down {
    color: var(--down);
  }

  .chg.flat {
    color: var(--ink2);
  }

  .chg.none {
    color: var(--ink3);
  }

  .chg span {
    font-size: 10px;
    margin-right: 2px;
  }

  .live-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--live);
  }

  .st {
    font: 500 var(--fs-12) / 1 var(--f-mono);
    border-radius: var(--r-chip);
    padding: 2px 4px;
  }

  .st-close,
  .st-missing {
    color: var(--ink3);
    background: var(--s2);
  }
</style>
