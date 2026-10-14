<script lang="ts">
  /**
   * 사업 개요 · 사업 사실(사업 절 맨 위 · 2026-10-14 개편, 명세 문제 9 — 사업 개요가 '근거 펼쳐 보기' 맨 아래에 접혀 있었다).
   * 분석 정본 원문 그대로: 사업 개요(`overview.business_summary`)는 펼친 채, 사업 사실(`financials.business_facts`)은 첫 건 펼침 + 나머지 접힘.
   * 말줄임 없이 문단으로(원문을 고치지 않는다).
   */
  import type { FinancialsBody, OverviewBody } from '../../../data/instrument';
  import { field } from '../view';

  let { overview, financials }: { overview: OverviewBody | null; financials: FinancialsBody | null } = $props();

  const summary = $derived(overview?.business_summary.text ?? null);
  const facts = $derived.by(() => {
    const v = financials?.business_facts.value;
    return Array.isArray(v) ? (v as unknown[]) : [];
  });
  const text = (f: unknown) => String(field(f, 'text') ?? '');
</script>

{#if summary}
  <p class="txt lead">{summary}</p>
{/if}
{#if facts.length}
  {#if !summary}<p class="txt lead">{text(facts[0])}</p>{/if}
  {#if facts.length > (summary ? 0 : 1)}
    <details class="facts">
      <summary>사업보고서 원문 {facts.length}건{summary ? '' : ' 중 나머지'}</summary>
      {#each facts.slice(summary ? 0 : 1) as f, i (i)}
        <p class="txt">{text(f)}</p>
      {/each}
    </details>
  {/if}
{/if}
{#if !summary && !facts.length}
  <p class="none">사업 개요 없음{financials?.business_facts.blank_reason ? ` — ${financials.business_facts.blank_reason}` : ''}</p>
{/if}

<style>
  .txt {
    margin-top: 8px;
    font-size: var(--fs-14);
    line-height: 1.65;
    color: var(--ink2);
    white-space: pre-line;
    overflow-wrap: anywhere;
    max-width: 92ch;
  }

  .txt.lead {
    margin-top: 0;
    color: var(--ink);
  }

  .facts summary {
    cursor: pointer;
    margin-top: 8px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .none {
    font-size: var(--fs-13);
    color: var(--ink3);
  }
</style>
