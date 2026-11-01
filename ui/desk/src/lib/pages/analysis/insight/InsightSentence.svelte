<script lang="ts">
  /**
   * AI 인사이트 문장 하나 — 글은 서버가 저장한 그대로, 끝의 [근거 n]을 누르면 그 문장이 인용한 사실(이름 · 값 · 출처 · 시점)이 아래로
   * 펼쳐진다. 근거 id 는 화면에 없다(정민님 2026-11-01 "근거같은거" · 시안 A). 후보 상세의 문장 묶음(`auto/AiSentences`)과 같은 모양.
   */
  import type { AiSentence } from '../../../data/aiSelection';
  import { kstStamp } from '../../../format';
  import { now } from '../../../now.svelte';
  import { factLabel, factValue } from '../../auto/candidates';

  let { sentence }: { sentence: AiSentence } = $props();

  let open = $state(false);
  // 다른 문장(새 분석 · 다른 종목)으로 바뀌면 접는다 — 같은 문장을 다시 받은 것(진행 중 다시 묻기)은 그대로.
  let seen = '';
  $effect.pre(() => {
    if (sentence.text !== seen) {
      seen = sentence.text;
      open = false;
    }
  });
</script>

<span class="s">{sentence.text}{#if sentence.facts.length || sentence.unresolved}<button type="button" class="ev" aria-expanded={open} onclick={() => (open = !open)}>근거 {sentence.facts.length + sentence.unresolved}</button>{/if}</span>
{#if open}
  <span class="facts" role="list">
    {#each sentence.facts as f, j (j)}
      <span class="f" role="listitem">
        <span class="l">{factLabel(f)}</span>
        <span class="v tnum">{factValue(f, now.minute)}</span>
        <span class="src">{f.source}{#if f.as_of} · {kstStamp(f.as_of, now.minute)}{/if}</span>
      </span>
    {/each}
    {#if sentence.unresolved > 0}<span class="gone">저장된 근거 목록에 없는 인용 {sentence.unresolved}건</span>{/if}
  </span>
{/if}

<style>
  .s {
    overflow-wrap: anywhere;
  }

  .ev {
    margin-left: 6px;
    padding: 0 6px;
    font: inherit;
    font-size: var(--fs-12);
    line-height: 1.6;
    color: var(--ink3);
    background: none;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    cursor: pointer;
    vertical-align: 1px;
    white-space: nowrap;
    transition: color var(--dur-hover) var(--ease);
  }

  .ev:hover,
  .ev[aria-expanded='true'] {
    color: var(--ink);
  }

  .ev:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  .facts {
    display: grid;
    gap: 6px;
    margin: 8px 0 4px;
    padding: 0 0 0 12px;
    border-left: 1px solid var(--line2);
  }

  .f {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 0 12px;
  }

  .l {
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .v {
    font-size: var(--fs-13);
    color: var(--ink);
    text-align: right;
  }

  .src {
    grid-column: 1 / -1;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .gone {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  @media (prefers-reduced-motion: reduce) {
    .ev {
      transition: none;
    }
  }
</style>
