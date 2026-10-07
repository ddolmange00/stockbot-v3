<script lang="ts">
  /**
   * 구획 — 머리(칸 표지 · 이름 · 상태 한 줄 · 이동 링크) + 몸통. 브리핑 보드와 같은 결: 박스 없이 위 가는 선 · 여백 · 글자 위계.
   * 상태 줄은 말줄임 없이 접힌다.
   */
  import type { Snippet } from 'svelte';
  import { router } from '../../router.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import type { Tone } from './view';

  let {
    id,
    eyebrow,
    title,
    meta = null,
    action,
    children,
  }: {
    id: string;
    eyebrow: string;
    title: string;
    meta?: { tone: Tone; text: string; tip?: string | null } | null;
    action?: { href: string; label: string };
    children: Snippet;
  } = $props();
</script>

<section class="zone" aria-labelledby="zone-{id}-t" data-zone={id}>
  <header class="zh">
    <div class="ttl">
      <span class="eyebrow" aria-hidden="true">{eyebrow}</span>
      <h2 id="zone-{id}-t">{title}</h2>
    </div>
    {#if meta}
      <span class="meta tone-{meta.tone}" use:tip={meta.tip ?? null}><span class="dot" aria-hidden="true"></span>{meta.text}</span>
    {/if}
    {#if action}<a class="act" href={router.href(action.href)}>{action.label}</a>{/if}
  </header>
  <div class="zb">{@render children()}</div>
</section>

<style>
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
    margin-bottom: 14px;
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

  .tone-warn {
    color: var(--warn);
  }

  .tone-crit {
    color: var(--crit);
  }

  .act {
    flex: none;
    padding-bottom: 2px;
    font-size: var(--fs-13);
    color: var(--ink2);
    white-space: nowrap;
    border-bottom: 1px solid transparent;
  }

  .act:hover {
    color: var(--ink);
    border-bottom-color: var(--line2);
  }

  .zb {
    min-width: 0;
  }
</style>
