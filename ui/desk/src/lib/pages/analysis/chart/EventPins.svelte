<script lang="ts">
  /**
   * 차트 사실 아이콘 층(시안 ChartPC — 상자도 그냥 점도 아닌 종류별 아이콘). 아이콘마다 바탕색 테두리(봉 위에서도 보임), 누르는 자리 28px.
   * 누르면 그 아이콘 옆에 팝오버가 아이콘에서 자란다(한 번에 하나, Esc · 바깥 누름 · 다시 누름으로 닫힘). 차트를 밀면 닫힌다.
   * 값은 서버 사실(chartEvents.ts) 그대로 — 이 층은 자리와 모양만 정한다.
   */
  import AnchorPopover from '../../../shell/AnchorPopover.svelte';
  import { popoverMotion } from '../../../shell/motion';
  import type { PinApi } from '../CandleChart.svelte';
  import { declutter, EVENT_ICON_PATH, EVENT_KIND_DEF, type ChartEvent, type EventKind } from '../chartEvents';

  let {
    api,
    events,
    visible,
    onmark,
    onsetup,
  }: {
    api: PinApi;
    events: readonly ChartEvent[];
    visible: Readonly<Record<EventKind, boolean>>;
    /** 공시 아이콘 팝오버의 "공시 보기"(부모의 공시 창). */
    onmark?: (id: string) => void;
    /** 셋업 아이콘 팝오버의 "차트에 이 셋업"(선을 그 셋업으로). */
    onsetup?: (key: string) => void;
  } = $props();

  const placed = $derived.by(() => {
    void api.tick;
    const pts: { e: ChartEvent; x: number; y: number }[] = [];
    for (const e of events) {
      if (!visible[e.kind]) continue;
      const at = api.at(e.index, e.price);
      if (at) pts.push({ e, x: at.x, y: at.y });
    }
    return declutter(pts);
  });

  let openKey = $state<string | null>(null);
  const buttons: Record<string, HTMLButtonElement | null> = $state({});
  const open = $derived(openKey ? (placed.find((p) => p.e.key === openKey) ?? null) : null);
  const anchor = $derived(openKey ? (buttons[openKey] ?? null) : null);

  // 차트를 밀거나 확대해 아이콘이 움직이면(또는 숨겨지면) 팝오버를 닫는다 — 떨어진 팝오버를 남기지 않는다.
  let openAt: { x: number; y: number } | null = null;
  $effect(() => {
    const p = open;
    if (!openKey) {
      openAt = null;
      return;
    }
    if (!p) {
      openKey = null;
      return;
    }
    const now = { x: p.x, y: p.y + p.dy };
    if (openAt && (Math.abs(openAt.x - now.x) > 3 || Math.abs(openAt.y - now.y) > 3)) openKey = null;
    else openAt = now;
  });

  function toggle(key: string) {
    openAt = null;
    openKey = openKey === key ? null : key;
  }

  function colorOf(e: ChartEvent): string {
    return e.tone === 'up' ? 'var(--up)' : e.tone === 'down' ? 'var(--down)' : EVENT_KIND_DEF[e.kind].color;
  }

  function fillOf(e: ChartEvent): string {
    if (e.filled) return colorOf(e);
    return e.icon === 'up' || e.icon === 'down' ? 'none' : 'var(--bg)';
  }
</script>

{#each placed as p (p.e.key)}
  {@const e = p.e}
  <button
    type="button"
    class="pin"
    class:on={openKey === e.key}
    class:ended={e.ended}
    style:left="{p.x}px"
    style:top="{p.y + p.dy}px"
    aria-label="{EVENT_KIND_DEF[e.kind].label} · {e.title} · {e.date}"
    aria-expanded={openKey === e.key}
    bind:this={buttons[e.key]}
    onclick={() => toggle(e.key)}
    transition:popoverMotion={{ origin: 'center' }}
  >
    <svg aria-hidden="true" width="14" height="14" viewBox="0 0 14 14">
      <path class="halo" d={EVENT_ICON_PATH[e.icon]} />
      <path d={EVENT_ICON_PATH[e.icon]} fill={fillOf(e)} stroke={colorOf(e)} stroke-width="1.6" stroke-linejoin="round" stroke-linecap="round" />
    </svg>
  </button>
{/each}

{#if open && anchor}
  {@const e = open.e}
  <AnchorPopover {anchor} label="{EVENT_KIND_DEF[e.kind].label} · {e.title}" onclose={() => (openKey = null)} width={272}>
    <div class="ph">
      <svg aria-hidden="true" width="14" height="14" viewBox="0 0 14 14"><path d={EVENT_ICON_PATH[e.icon]} fill={fillOf(e)} stroke={colorOf(e)} stroke-width="1.6" stroke-linejoin="round" stroke-linecap="round" /></svg>
      <span class="pk">{EVENT_KIND_DEF[e.kind].label} · {e.date}</span>
      <button type="button" class="px press" aria-label="닫기" onclick={() => (openKey = null)}>
        <svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18" /></svg>
      </button>
    </div>
    <p class="pt">{e.title}</p>
    {#if e.state}<p class="ps" class:ended={e.ended}>{e.state}</p>{/if}
    {#each e.lines as line, k (k)}<p class="pl tnum">{line}</p>{/each}
    {#if (e.markId && onmark) || (e.setupKey && onsetup && !e.ended)}
      <div class="pa">
        {#if e.markId && onmark}<button type="button" class="lk press" onclick={() => { onmark?.(e.markId as string); openKey = null; }}>공시 보기</button>{/if}
        {#if e.setupKey && onsetup && !e.ended}<button type="button" class="lk press" onclick={() => { onsetup?.(e.setupKey as string); openKey = null; }}>차트에 이 셋업 선</button>{/if}
      </div>
    {/if}
  </AnchorPopover>
{/if}

<style>
  /* 누르는 자리 28px(아이콘 14px + 사방 7px) — 칸 위 좌표의 가운데에 놓는다. */
  .pin {
    position: absolute;
    width: 28px;
    height: 28px;
    margin: -14px 0 0 -14px;
    display: grid;
    place-items: center;
    pointer-events: auto;
    border-radius: 50%;
    cursor: pointer;
  }

  .pin svg {
    overflow: visible;
    transition: transform var(--dur-press) var(--ease-out);
  }

  .pin:active svg {
    transform: scale(0.97);
  }

  .pin.on svg {
    transform: scale(1.2);
  }

  @media (hover: hover) and (pointer: fine) {
    .pin:hover svg {
      transform: scale(1.2);
    }
  }

  .pin.ended {
    opacity: 0.75;
  }

  .halo {
    fill: none;
    stroke: var(--bg);
    stroke-width: 4;
    stroke-linejoin: round;
    stroke-linecap: round;
  }

  .ph {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: -4px -6px 4px 0;
  }

  .pk {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .px {
    margin-left: auto;
    width: 32px;
    height: 32px;
    display: grid;
    place-items: center;
    border-radius: var(--r-chip);
    color: var(--ink3);
  }

  .pt {
    font-size: 15px;
    font-weight: 600;
    line-height: 1.35;
  }

  .ps {
    margin-top: 2px;
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .ps.ended {
    color: var(--ink3);
  }

  .pl {
    margin-top: 4px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .pa {
    display: flex;
    gap: 12px;
    margin-top: 8px;
  }

  .lk {
    min-height: 32px;
    font-size: var(--fs-13);
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 3px;
    text-decoration-color: var(--line2);
  }
</style>
