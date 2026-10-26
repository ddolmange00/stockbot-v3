<script lang="ts">
  /**
   * 사업 개요 · 사업 사실(사업 절 맨 위 · 2026-10-14 개편, 명세 문제 9 — 사업 개요가 '근거 펼쳐 보기' 맨 아래에 접혀 있었다).
   * 분석 정본 원문 그대로: 사업 개요(`overview.business_summary`)는 펼친 채, 사업 사실(`financials.business_facts`)은 첫 건 펼침 + 나머지 접힘.
   * 말줄임 없이 문단으로(원문을 고치지 않는다).
   * 폰(≤ 760px, 2026-10-26): 문단 15px · 줄 간격 1.6, 원문 접기 머리는 누르는 높이 44px.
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
  /** 펼친 첫 문단 다음의 원문 — 사업 개요가 첫 사업 사실과 같은 글이면(미장 10-K Item 1 첫 발췌) 그 건은 다시 싣지 않는다(한 사실 한 곳). */
  const rest = $derived.by(() => {
    if (!summary) return facts.slice(1);
    return facts.length && text(facts[0]).trim() === summary.trim() ? facts.slice(1) : facts;
  });
</script>

{#if summary}
  <p class="txt lead">{summary}</p>
{/if}
{#if facts.length}
  {#if !summary}<p class="txt lead">{text(facts[0])}</p>{/if}
  {#if rest.length}
    <details class="facts">
      <summary>사업보고서 원문 {rest.length === facts.length ? `${facts.length}건` : `${facts.length}건 중 나머지 ${rest.length}건`}</summary>
      {#each rest as f, i (i)}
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

  @media (max-width: 760px) {
    .txt {
      font-size: 15px;
      line-height: 1.6;
    }

    .facts summary {
      margin-top: 4px;
      padding: 12px 0;
      font-size: 15px;
    }

    .none {
      font-size: 14px;
    }
  }
</style>
