<script lang="ts">
  /**
   * 보드 칸 — 머리(칸 id · 이름 · 연결 상태 · 이동 링크) + 몸통. 접힌 칸은 머리 한 줄만 보이고 [펼치기]로 연다(§5.1 세션 표).
   * 머리 오른쪽 문구 = 값이 오기 전에는 받을 조회 모델 이름, 값이 오면 구획 상태 한 줄(§15 state — 상태 색 · as-of · 사유).
   * 좁은 칸(360px 이하)에서는 상태 문구가 이름 아래 줄로 내려간다. 문구는 말줄임 없이 접힌다(300px 이하 칸은 두 줄 자리를 늘 잡는다).
   */
  import type { Snippet } from 'svelte';
  import { router } from '../../router.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import type { ZoneId } from './board';
  import type { ZoneLine } from './view';

  let {
    id,
    title,
    meta,
    folded = false,
    ontoggle,
    action,
    children,
  }: {
    id: ZoneId;
    title: string;
    /** 값 전 = 받을 조회 모델 이름, 값 뒤 = 구획 상태 한 줄(§15 state — 상태 색 + 문장 + 원문 툴팁). */
    meta: string | ZoneLine;
    folded?: boolean;
    /** 있으면 접기/펼치기 단추를 둔다. */
    ontoggle?: () => void;
    /** 머리 오른쪽 이동 링크(전체 보기 등). 앱 안 주소만. */
    action?: { href: string; label: string };
    children: Snippet;
  } = $props();

  const line = $derived(typeof meta === 'string' ? null : meta);
</script>

<section class="zone" class:folded aria-labelledby="zone-{id}-t" data-zone={id}>
  <header class="zh">
    <span class="zid mono" aria-hidden="true">{id}</span>
    <h2 id="zone-{id}-t">{title}</h2>
    {#if line}
      <span class="meta tone-{line.tone}" use:tip={line.tip}><span class="dot" aria-hidden="true"></span>{line.text}</span>
    {:else}
      <span class="meta">{meta}</span>
    {/if}
    {#if action && !folded}<a class="act" href={router.href(action.href)}>{action.label}</a>{/if}
    {#if ontoggle}
      <button type="button" class="fold" aria-expanded={!folded} onclick={ontoggle}>{folded ? '펼치기' : '접기'}</button>
    {/if}
  </header>
  {#if !folded}
    <div class="zb">{@render children()}</div>
  {/if}
</section>

<style>
  .zone {
    container-type: inline-size;
    display: grid;
    grid-template-rows: auto minmax(0, 1fr);
    align-content: start;
    height: 100%;
    min-width: 0;
    background: var(--s1);
    border: 1px solid var(--line);
    border-radius: var(--r-panel);
  }

  .zone.folded {
    height: auto;
    grid-template-rows: auto;
  }

  .zh {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    column-gap: 8px;
    min-height: var(--zone-head-h);
    padding: 8px 12px;
    min-width: 0;
  }

  .zid {
    flex: none;
    font-size: var(--fs-12);
    color: var(--accent);
  }

  h2 {
    flex: none;
    font-size: var(--fs-15);
    font-weight: 600;
    line-height: 24px;
    color: var(--ink);
    white-space: nowrap;
  }

  /* 상태 줄은 말줄임 없이 접힌다(두 줄까지 — 좁은 칸은 두 줄 자리를 늘 잡아 값이 와도 머리 높이가 그대로다). */
  .meta {
    flex: 1 1 0;
    min-width: 0;
    font-size: var(--fs-12);
    line-height: 18px;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .dot {
    display: inline-block;
    width: 6px;
    height: 6px;
    margin-right: 6px;
    border-radius: 50%;
    vertical-align: 1px;
    background: currentColor;
  }

  .tone-ok .dot {
    color: var(--ok);
  }

  .tone-warn {
    color: var(--warn);
  }

  .tone-crit {
    color: var(--crit);
  }

  .tone-muted .dot {
    color: var(--ink3);
  }

  .act {
    flex: none;
    padding: 2px 4px;
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink2);
    white-space: nowrap;
    transition: color var(--dur-hover) var(--ease);
  }

  .act:hover {
    color: var(--ink);
  }

  .fold {
    flex: none;
    height: 26px;
    padding: 0 10px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink2);
    transition: background var(--dur-hover) var(--ease);
  }

  .fold:hover {
    background: var(--s2);
    color: var(--ink);
  }

  .zb {
    min-width: 0;
    padding: 0 12px 12px;
  }

  @container (max-width: 360px) {
    .zone:not(.folded) .meta {
      order: 9;
      flex-basis: 100%;
    }
  }

  /* 12열 중 2~3열 칸(B · D · G · H — 300px 이하): 상태 줄이 두 줄로 접히므로 골격 때부터 두 줄 자리를 잡는다(CLS 0). */
  @container (max-width: 300px) {
    .zone:not(.folded) .meta {
      min-height: 36px;
    }
  }
</style>
