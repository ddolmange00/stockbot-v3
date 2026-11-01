<script lang="ts">
  /**
   * AI 문장 묶음 하나(후보 상세 — 봇이 고른 이유 · AI 판단 · 반대 논거 …). 문장은 서버가 저장한 그대로(한국어), 문장마다 [근거 n] 을 누르면
   * 그 문장이 인용한 사실(이름 · 값 · 출처 · 시점)이 펼쳐진다 — 근거 id 는 화면에 쓰지 않는다(정민님 2026-11-01 "근거같은거" · 시안 A).
   */
  import type { AiSentence } from '../../data/aiSelection';
  import { kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import { factLabel, factValue } from './candidates';

  let { title, sentences, tone = 'plain' }: { title: string; sentences: readonly AiSentence[]; tone?: 'plain' | 'bear' } = $props();

  let open = $state<Set<number>>(new Set());
  // 다른 문장(다른 종목 · 새 검수)으로 바뀌면 펼친 근거를 닫는다 — 같은 문장을 다시 받은 것(1분 갱신)은 그대로 둔다.
  const ident = $derived(JSON.stringify(sentences.map((s) => s.text)));
  let seen = '';
  $effect.pre(() => {
    if (ident !== seen) {
      seen = ident;
      open = new Set();
    }
  });
  function toggle(i: number) {
    const next = new Set(open);
    if (next.has(i)) next.delete(i);
    else next.add(i);
    open = next;
  }
</script>

{#if sentences.length}
  <div class="sec" class:bear={tone === 'bear'}>
    <span class="k">{title}</span>
    {#each sentences as s, i (i)}
      <div class="line">
        <p>
          {s.text}
          {#if s.facts.length}
            <button type="button" class="ev" aria-expanded={open.has(i)} onclick={() => toggle(i)}>근거 {s.facts.length}</button>
          {/if}
        </p>
        {#if open.has(i)}
          <dl class="facts">
            {#each s.facts as f, j (j)}
              <div>
                <dt>{factLabel(f)}</dt>
                <dd class="v tnum">{factValue(f, now.minute)}</dd>
                <dd class="src">{f.source}{#if f.as_of} · {kstStamp(f.as_of, now.minute)}{/if}</dd>
              </div>
            {/each}
          </dl>
          {#if s.unresolved > 0}<p class="gone">저장된 근거 목록에 없는 인용 {s.unresolved}건</p>{/if}
        {/if}
      </div>
    {/each}
  </div>
{/if}

<style>
  .sec {
    display: grid;
    gap: 4px;
    min-width: 0;
  }

  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .line {
    display: grid;
    gap: 4px;
  }

  p {
    margin: 0;
    font-size: var(--fs-15);
    line-height: 1.6;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .ev {
    margin-left: 6px;
    padding: 0 6px;
    font: inherit;
    font-size: var(--fs-12);
    color: var(--ink3);
    background: none;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    cursor: pointer;
    vertical-align: 1px;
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
    margin: 0 0 4px;
    padding: 8px 0 8px 12px;
    border-left: 1px solid var(--line2);
  }

  .facts div {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 0 12px;
  }

  dt {
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  dd {
    margin: 0;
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

  p.gone {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  @media (prefers-reduced-motion: reduce) {
    .ev {
      transition: none;
    }
  }
</style>
