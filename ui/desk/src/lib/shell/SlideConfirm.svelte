<script lang="ts">
  /**
   * P-11 밀어서 확인 컨트롤(plan/UI.md §6 · §9 RewampUI slide-to-confirm-button) — 확인 → 진행 → 결과를 한 컨트롤에.
   * 상태 전이는 slide.ts 가 정한다. 손잡이를 끝까지 끌고 놓아야 보낸다(끝 전에 놓으면 제자리). 키보드 = 손잡이에 포커스 뒤
   * Enter 를 1.2초 누르고 있기. 보낸 뒤 손잡이는 `server`(영수증 phase)에만 따라 움직인다 — 시간으로 채우는 진행 없음.
   * 모션 줄이기면 손잡이 이동 애니메이션을 끈다.
   */
  import { untrack } from 'svelte';
  import { handlePosition, initialSlide, slide, type ServerPhase, type SlideEvent } from './slide';

  let {
    label,
    enabled,
    server,
    onfire,
  }: {
    /** 무엇을 보내는가(손잡이 설명·트랙 글자). */
    label: string;
    /** 서버가 지금 허용하는가 — 거짓이면 손 입력을 무시한다. */
    enabled: boolean;
    /** 보낸 뒤의 서버 상태(영수증 phase). */
    server: ServerPhase | null;
    /** 끝까지 밀었을 때(또는 Enter 1.2초) 한 번. */
    onfire: () => void;
  } = $props();

  const HANDLE = 44;
  const PAD = 3;

  let s = $state(initialSlide());
  let trackWidth = $state(0);
  let raf = 0;

  const travel = $derived(Math.max(0, trackWidth - HANDLE - PAD * 2));
  const pos = $derived(handlePosition(s));
  const sent = $derived(!['idle', 'dragging', 'holding'].includes(s.phase));
  const hint = $derived(
    !enabled ? '보낼 수 없음' : s.phase === 'holding' ? '누르고 있기…' : s.phase === 'dragging' ? '끝까지 밀기' : `밀어서 보내기 — ${label}`,
  );

  function apply(event: SlideEvent): void {
    const step = slide(s, event, enabled);
    s = step.state;
    if (step.fire) onfire();
  }

  $effect(() => {
    const phase = server;
    if (phase) untrack(() => apply({ t: 'server', phase }));
  });

  function stopTicking(): void {
    if (raf) cancelAnimationFrame(raf);
    raf = 0;
  }

  function tick(): void {
    apply({ t: 'tick', at: performance.now() });
    raf = s.phase === 'holding' ? requestAnimationFrame(tick) : 0;
  }

  function onPointerDown(event: PointerEvent): void {
    if (event.button !== 0) return;
    (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
    apply({ t: 'pointerDown', x: event.clientX, travel });
  }

  function onKeyDown(event: KeyboardEvent): void {
    if (event.key !== 'Enter' && event.key !== ' ') return;
    // Enter/Space 의 합성 클릭으로 보내지 않는다. Enter 만 누르기 시간으로 보낸다.
    event.preventDefault();
    if (event.key !== 'Enter') return;
    apply({ t: 'keyDown', at: performance.now(), repeat: event.repeat });
    if (s.phase === 'holding' && !raf) raf = requestAnimationFrame(tick);
  }

  function onKeyUp(event: KeyboardEvent): void {
    if (event.key !== 'Enter') return;
    stopTicking();
    apply({ t: 'keyUp' });
  }

  function onBlur(): void {
    stopTicking();
    apply({ t: 'blur' });
  }

  $effect(() => () => stopTicking());

  const STOPS = [
    { key: 'sending', text: '전송 중' },
    { key: 'accepted', text: '접수됨' },
    { key: 'done', text: '완료' },
  ] as const;
</script>

<div
  class="track"
  class:off={!enabled && !sent}
  class:sent
  data-phase={s.phase}
  bind:clientWidth={trackWidth}
  style:--pos={pos}
  style:--travel="{travel}px"
>
  <span class="fill" aria-hidden="true"></span>
  {#if sent}
    <ol class="stops" aria-hidden="true">
      {#each STOPS as stop (stop.key)}
        <li class:on={s.phase === stop.key}>{stop.text}</li>
      {/each}
    </ol>
  {:else}
    <span class="hint" aria-hidden="true">{hint}</span>
  {/if}
  <button
    type="button"
    class="handle"
    aria-label={`${label} — 손잡이를 끝까지 밀거나, 포커스 뒤 Enter 를 1.2초 누르고 있으면 보낸다`}
    aria-disabled={!enabled || sent}
    onpointerdown={onPointerDown}
    onpointermove={(e) => apply({ t: 'pointerMove', x: e.clientX })}
    onpointerup={() => apply({ t: 'pointerUp' })}
    onpointercancel={() => apply({ t: 'pointerCancel' })}
    onlostpointercapture={() => apply({ t: 'pointerCancel' })}
    onkeydown={onKeyDown}
    onkeyup={onKeyUp}
    onblur={onBlur}
    onclick={(e) => e.preventDefault()}
  >
    {#if s.phase === 'done'}
      <svg class="check" viewBox="0 0 20 20" width="20" height="20" aria-hidden="true"><path d="M4 10.5l4 4 8-9" /></svg>
      <span class="sr">완료</span>
    {:else if s.phase === 'refused' || s.phase === 'failed'}
      <svg viewBox="0 0 20 20" width="18" height="18" aria-hidden="true"><path d="M5 5l10 10M15 5L5 15" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" /></svg>
      <span class="sr">{s.phase === 'refused' ? '거부' : '전달 실패'}</span>
    {:else if s.phase === 'unknown'}
      <span class="q" aria-hidden="true">?</span>
      <span class="sr">결과 미확정 — 서버 영수증을 아직 받지 못함</span>
    {:else if s.phase === 'sending' || s.phase === 'accepted'}
      <span class="dot" aria-hidden="true"></span>
      <span class="sr">{s.phase === 'sending' ? '전송 중' : '접수됨'}</span>
    {:else}
      <svg viewBox="0 0 20 20" width="18" height="18" aria-hidden="true"><path d="M7 4l6 6-6 6" stroke="currentColor" stroke-width="1.8" fill="none" stroke-linecap="round" stroke-linejoin="round" /></svg>
    {/if}
  </button>
</div>

<style>
  .track {
    position: relative;
    height: 50px;
    border: 1px solid var(--line2);
    border-radius: 999px;
    background: var(--s1);
    overflow: hidden;
    user-select: none;
    touch-action: none;
  }

  .track.off {
    opacity: 0.5;
  }

  .fill {
    position: absolute;
    inset: 0 auto 0 0;
    width: calc(var(--pos) * var(--travel) + 50px);
    background: var(--s3);
    border-radius: 999px;
    transition: width 180ms var(--ease);
  }

  .track[data-phase='dragging'] .fill,
  .track[data-phase='holding'] .fill {
    transition: none;
  }

  .track[data-phase='refused'] .fill,
  .track[data-phase='failed'] .fill {
    background: var(--warn-soft);
  }

  .hint {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 0 16px 0 56px;
    font-size: var(--fs-13);
    color: var(--ink2);
    pointer-events: none;
  }

  .stops {
    position: absolute;
    inset: 0;
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    align-items: center;
    margin: 0;
    padding: 0 12px 0 56px;
    list-style: none;
    font-size: var(--fs-12);
    color: var(--ink3);
    pointer-events: none;
  }

  .stops li {
    text-align: center;
  }

  .stops li.on {
    color: var(--ink);
    font-weight: 600;
  }

  .handle {
    position: absolute;
    top: 2px;
    left: 3px;
    width: 44px;
    height: 44px;
    display: grid;
    place-items: center;
    border-radius: 999px;
    background: var(--s3);
    border: 1px solid var(--line2);
    color: var(--ink);
    cursor: grab;
    transform: translate3d(calc(var(--pos) * var(--travel)), 0, 0);
    transition: transform 240ms var(--ease);
    touch-action: none;
  }

  .track[data-phase='dragging'] .handle,
  .track[data-phase='holding'] .handle {
    transition: none;
  }

  .track[data-phase='dragging'] .handle {
    cursor: grabbing;
  }

  .handle[aria-disabled='true'] {
    cursor: not-allowed;
  }

  .handle:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  .dot {
    width: 10px;
    height: 10px;
    border-radius: 999px;
    background: var(--ink);
  }

  .q {
    font-weight: 600;
    color: var(--ink);
  }

  .check path {
    fill: none;
    stroke: var(--ok);
    stroke-width: 2.2;
    stroke-linecap: round;
    stroke-linejoin: round;
    stroke-dasharray: 22;
    stroke-dashoffset: 22;
    animation: draw 320ms var(--ease) forwards;
  }

  @keyframes draw {
    to {
      stroke-dashoffset: 0;
    }
  }

  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }

  :global([data-motion='reduce']) .handle,
  :global([data-motion='reduce']) .fill {
    transition: none;
  }

  :global([data-motion='reduce']) .check path {
    animation: none;
    stroke-dashoffset: 0;
  }

  @media (prefers-reduced-motion: reduce) {
    .handle,
    .fill {
      transition: none;
    }

    .check path {
      animation: none;
      stroke-dashoffset: 0;
    }
  }
</style>
