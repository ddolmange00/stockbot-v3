<script lang="ts">
  /**
   * 계좌 구획 — TERDIEN 시안(AcctHoldings·Fills·Plan): 박스 없이 위 가는 줄 · 머리 = 14px 제목 + 12px 흐린 메타(상태 점은 색이 아니라
   * 의미가 있을 때만). 자동매매 쪽 Section 과 따로 둔다(계좌 = A 트랙 소유, 모양만 같은 문법).
   */
  import type { Snippet } from 'svelte';
  import { tip } from '../../shell/tooltip.svelte';

  type Tone = 'ok' | 'warn' | 'crit' | 'muted';

  let {
    id,
    title,
    meta = null,
    rule = true,
    children,
  }: {
    id: string;
    title: string;
    meta?: { tone: Tone; text: string; tip?: string | null } | null;
    /** 위 가는 줄(첫 구획이 판독줄 바로 아래면 끈다). */
    rule?: boolean;
    children: Snippet;
  } = $props();
</script>

<section class="z" class:rule aria-labelledby="acct-{id}-t" data-zone={id}>
  <div class="ds-zh">
    <h2 id="acct-{id}-t">{title}</h2>
    {#if meta}
      <span class="m tone-{meta.tone}" use:tip={meta.tip ?? null}>{#if meta.tone !== 'muted'}<span class="dot" aria-hidden="true"></span>{/if}{meta.text}</span>
    {/if}
  </div>
  {@render children()}
</section>

<style>
  .z {
    display: grid;
    align-content: start;
    min-width: 0;
    padding: 12px 0 18px;
  }

  .z.rule {
    border-top: 1px solid var(--line);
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
</style>
