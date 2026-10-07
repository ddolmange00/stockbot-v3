<script lang="ts">
  /**
   * 보드 구획 — 머리(영문 표지 · 이름 · 연결 상태 · 이동 링크) + 몸통. 박스 없이 위 가는 선과 여백으로 나눈다.
   * 접힌 구획은 머리 한 줄만 보이고 [펼치기]로 연다. 머리 오른쪽 문구 = 값이 오기 전에는 받을 조회 모델 이름, 값이 오면
   * 구획 상태 한 줄(§15 state — 상태 색 · as-of · 사유). 문구는 말줄임 없이 접힌다.
   * 상태 색은 앞의 작은 점에만 싣고 글자는 흐리게 둔다(2026-09-27 대표님 "주의 문구가 사방에 너무 많아" — 칸마다 호박 글자 없음).
   * `lead` = 이름 바로 옆에 붙는 짧은 머리 정보(세션 요약의 세션 · 기준일 · as-of 등).
   */
  import type { Snippet } from 'svelte';
  import { router } from '../../router.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import { ZONES, type ZoneId } from './board';
  import type { ZoneLine } from './view';

  let {
    id,
    title,
    meta,
    folded = false,
    ontoggle,
    action,
    lead,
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
    /** 이름 바로 옆 한 줄(작은 글씨) — 머리 정보. */
    lead?: Snippet;
    children: Snippet;
  } = $props();

  const line = $derived(typeof meta === 'string' ? null : meta);
</script>

<section class="zone" class:folded aria-labelledby="zone-{id}-t" data-zone={id}>
  <header class="zh">
    <div class="ttl">
      <span class="eyebrow" aria-hidden="true">{ZONES[id].eyebrow}</span>
      <h2 id="zone-{id}-t">{title}</h2>
    </div>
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
    <div class="zb">{@render children()}</div>
  {/if}
</section>

<style>
  /* 박스 없는 구획(2026-09-24 대표님 "박스 하나에 의존해서 … 하지 말라했다" · UIUX 규칙 "필요하거나 강조할 때만 박스") —
     면·테두리·모서리 없이 위 가는 선 한 줄과 여백·글자 위계로 나눈다. */
  .zone {
    container-type: inline-size;
    display: grid;
    align-content: start;
    min-width: 0;
    border-top: 1px solid var(--line);
    padding-top: 14px;
  }

  .zh {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    column-gap: 16px;
    row-gap: 4px;
    min-width: 0;
    margin-bottom: 16px;
  }

  /* 제목은 줄어들 수 있다 — 긴 제목이 폰 화면 밖으로 밀려 나가지 않고 줄을 바꾼다(2026-09-28 폰 점검). */
  .ttl {
    display: grid;
    gap: 4px;
    flex: 0 1 auto;
    min-width: 0;
  }

  .eyebrow {
    font: 500 12px / 1 var(--f-mono);
    letter-spacing: 0.22em;
    text-transform: uppercase;
    color: var(--ink3);
  }

  h2 {
    font-size: var(--fs-18);
    font-weight: 600;
    line-height: 1.25;
    letter-spacing: -0.01em;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  /* 상태 줄은 말줄임 없이 접힌다. */
  .meta {
    flex: 1 1 220px;
    min-width: 0;
    padding-bottom: 2px;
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

  .tone-warn .dot {
    color: var(--warn);
  }

  .tone-crit .dot {
    color: var(--crit);
  }

  .lead {
    flex: 0 1 auto;
    min-width: 0;
    padding-bottom: 2px;
  }

  .tone-muted .dot {
    color: var(--ink3);
  }

  .act,
  .fold {
    flex: none;
    padding-bottom: 2px;
    font-size: var(--fs-13);
    color: var(--ink2);
    white-space: nowrap;
    border-bottom: 1px solid transparent;
    transition:
      color var(--dur-hover) var(--ease),
      border-color var(--dur-hover) var(--ease);
  }

  .act:hover,
  .fold:hover {
    color: var(--ink);
    border-bottom-color: var(--line2);
  }

  .zb {
    min-width: 0;
  }
</style>
