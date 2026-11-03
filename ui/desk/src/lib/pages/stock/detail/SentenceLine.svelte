<script lang="ts">
  /**
   * AI 판단 탭의 한 항목 = 한 줄(시안 A+ `sline`): 문장은 한 줄로 접혀 있고 누르면 펼쳐져 그 문장이 인용한 사실(이름 · 값 · 출처 · 시점)이
   * 아래에 붙는다. 문장 · 사실은 서버가 저장한 그대로 — 근거 id 는 화면에 쓰지 않는다.
   */
  import type { AiSentence } from '../../../data/aiSelection';
  import { kstStamp } from '../../../format';
  import { now } from '../../../now.svelte';
  import { factLabel, factValue } from '../../auto/candidates';

  let { sentence, head = '', tone = 'plain' }: { sentence: AiSentence; head?: string; tone?: 'plain' | 'warn' } = $props();
  let open = $state(false);
  const n = $derived(sentence.facts.length);
</script>

<div class="sl">
  <button type="button" class="sum" aria-expanded={open} onclick={() => (open = !open)}>
    <span class="tx">{#if head}<span class="hk" class:warn={tone === 'warn'}>{head}</span> {/if}{sentence.text}</span>
    {#if n}<span class="cnt">근거 {n}</span>{/if}
  </button>
  {#if open && (n || sentence.unresolved)}
    <ul class="src">
      {#each sentence.facts as f, i (i)}
        <li>
          <span class="fl">{factLabel(f)}</span><span class="fv tnum">{factValue(f, now.minute)}</span>
          <span class="fs">{f.source}{#if f.as_of} · {kstStamp(f.as_of, now.minute)}{/if}</span>
        </li>
      {/each}
      {#if sentence.unresolved > 0}<li class="gone">저장된 근거 목록에 없는 인용 {sentence.unresolved}건</li>{/if}
    </ul>
  {/if}
</div>

<style>
  .sl {
    border-top: 1px solid var(--line);
  }

  .sum {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: baseline;
    gap: 12px;
    width: 100%;
    padding: 6px 0;
    border: 0;
    background: none;
    color: var(--ink);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .sum:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  .tx {
    display: block;
    min-width: 0;
    font-size: var(--fs-14);
    line-height: 1.45;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .sum[aria-expanded='true'] .tx {
    white-space: normal;
    overflow: visible;
    overflow-wrap: anywhere;
  }

  .hk {
    margin-right: 4px;
    color: var(--ink2);
  }

  .hk.warn {
    color: var(--warn);
  }

  .cnt {
    font-size: var(--fs-12);
    color: var(--ink3);
    white-space: nowrap;
  }

  .src {
    display: grid;
    gap: 2px;
    margin: 0 0 8px;
    padding: 0;
    list-style: none;
  }

  .src li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    column-gap: 12px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .fl {
    overflow-wrap: anywhere;
  }

  .fv {
    color: var(--ink2);
    text-align: right;
  }

  .fs {
    grid-column: 1 / -1;
    overflow-wrap: anywhere;
  }

  .gone {
    display: block;
  }
</style>
