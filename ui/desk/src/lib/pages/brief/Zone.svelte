<script lang="ts">
  /**
   * 보드 구획 — 머리(이름 · 상태 한 줄 · 이동 링크) + 몸통. 상자 없이: 구획 사이는 띠(TodayBoard)의 가는 선과 여백, 구획 안은 글자 위계.
   * 머리 = 이름(15 · 600, 객체 이름 굵기) 왼쪽, 상태 한 줄(12 · 흐림)은 오른쪽 끝(승인 시안 BriefPC). 상태 색은 앞 작은 점에만.
   * 값이 오기 전 상태 자리 = 받을 조회 모델 이름, 값이 오면 구획 상태 한 줄(§15 state — 상태 색 · as-of · 사유, 원문은 툴팁).
   * `folded`/`ontoggle` = 구획이 정한 접힘(머리 한 줄만). 폰(≤760px)은 그와 별개로 긴 몸통을 처음 높이까지만 보이고
   * [자세히]로 펼친다(승인 시안 Main — 접힌 동안에도 위 행들은 보인다, 값은 숨기지 않고 펼치면 전부).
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
    lead,
    phoneFold = true,
    children,
  }: {
    id: ZoneId | string;
    title: string;
    /** 값 전 = 받을 조회 모델 이름, 값 뒤 = 구획 상태 한 줄(§15 state — 상태 색 + 문장 + 원문 툴팁). */
    meta: string | ZoneLine;
    folded?: boolean;
    /** 있으면 접기/펼치기 단추를 둔다. */
    ontoggle?: () => void;
    /** 머리 오른쪽 이동 링크(전체 보기 등). 앱 안 주소만. */
    action?: { href: string; label: string };
    /** 이름 바로 옆 한 줄(작은 글씨) — 머리 정보. */
    lead?: Snippet;
    /** 폰에서 긴 몸통을 접어 [자세히]로 펼칠지(지수 띠 · 요약처럼 늘 다 보일 구획은 끈다). */
    phoneFold?: boolean;
    children: Snippet;
  } = $props();

  const line = $derived(typeof meta === 'string' ? null : meta);
  /** 폰 접힘 높이(px) — 이보다 긴 몸통만 [자세히]가 선다. */
  const CLIP = 300;
  let inner = $state(0);
  let more = $state(false);
  const long = $derived(phoneFold && inner > CLIP + 40);
</script>

<section class="zone" class:folded aria-labelledby="zone-{id}-t" data-zone={id}>
  <header class="zh">
    <h2 id="zone-{id}-t">{title}</h2>
    {#if lead}<div class="lead">{@render lead()}</div>{/if}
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
    <div class="zb" class:clip={long && !more} style:--clip="{CLIP}px">
      <div bind:clientHeight={inner}>{@render children()}</div>
    </div>
    {#if long}
      <button type="button" class="more" aria-expanded={more} onclick={() => (more = !more)}>{more ? '접기' : '자세히'}</button>
    {/if}
  {/if}
</section>

<style>
  .zone {
    container-type: inline-size;
    display: grid;
    align-content: start;
    min-width: 0;
  }

  .zh {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    column-gap: 8px;
    row-gap: 2px;
    min-width: 0;
    margin-bottom: 8px;
  }

  h2 {
    flex: 0 1 auto;
    min-width: 0;
    font-size: 15px;
    font-weight: 600;
    line-height: 1.4;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .lead {
    flex: 0 1 auto;
    min-width: 0;
  }

  /* 상태 한 줄 = 오른쪽 끝, 말줄임 없이 접힌다. */
  .meta {
    flex: 0 1 auto;
    min-width: 0;
    margin-left: auto;
    font-size: var(--fs-12);
    line-height: 18px;
    color: var(--ink3);
    text-align: right;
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

  .tone-warn .dot {
    color: var(--warn);
  }

  .tone-crit .dot {
    color: var(--crit);
  }

  .tone-muted .dot {
    color: var(--ink3);
  }

  .act,
  .fold {
    flex: none;
    font-size: var(--fs-12);
    color: var(--ink2);
    white-space: nowrap;
    transition: color var(--dur-hover) var(--ease);
  }

  .act:hover,
  .fold:hover {
    color: var(--pt);
  }

  .zb {
    min-width: 0;
  }

  .more {
    display: none;
  }

  /* 폰 = 긴 몸통은 처음 높이까지만, [자세히] 한 줄(누름 높이 44px). */
  @media (max-width: 760px) {
    .zb.clip {
      max-height: var(--clip);
      overflow: hidden;
    }

    .more {
      display: block;
      width: 100%;
      min-height: 44px;
      font-size: var(--fs-14);
      color: var(--ink2);
      text-align: center;
      border-top: 1px solid var(--line);
    }

    h2 {
      font-size: 16px;
    }
  }
</style>
