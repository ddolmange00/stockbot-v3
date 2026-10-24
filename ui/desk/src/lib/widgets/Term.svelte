<script lang="ts">
  /**
   * 생산자 코드 한 개를 화면 말로(사전 glossary.ts). 코드 글자는 화면에도 툴팁에도 내지 않는다(FIX-1025 E13) — 사전에 없는
   * 코드는 흐린 "설명이 아직 없는 값"(코드는 개발자 콘솔에). null 은 `empty` 글자(호출자가 사유를 옆에 둔다).
   */
  import { term, unknownTerm, type Domain } from '../glossary';

  let { domain, code, empty = '—' }: { domain: Domain; code: string | null | undefined; empty?: string } = $props();

  const t = $derived(term(domain, code));
</script>

{#if t}<span class="term" class:unknown={!t.known}>{t.known ? t.text : unknownTerm(domain, t.code)}</span>{:else}<span class="empty">{empty}</span>{/if}

<style>
  .unknown {
    color: var(--ink3);
  }

  .empty {
    color: var(--ink3);
  }
</style>
