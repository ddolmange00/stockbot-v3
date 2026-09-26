<script lang="ts">
  /**
   * 생산자 코드 한 개를 화면 말로(사전 glossary.ts) — 원 코드는 툴팁. 모르는 코드는 원문 그대로 흐린 고정폭 + "번역 없음"(숨기지 않음).
   * null 은 `empty` 글자(호출자가 사유를 옆에 둔다).
   */
  import { codeTip, term, type Domain } from '../glossary';
  import { tip } from '../shell/tooltip.svelte';

  let { domain, code, empty = '—' }: { domain: Domain; code: string | null | undefined; empty?: string } = $props();

  const t = $derived(term(domain, code));
</script>

{#if t}<span class="term" class:unknown={!t.known} use:tip={codeTip(t)}>{t.text}</span>{:else}<span class="empty">{empty}</span>{/if}

<style>
  .unknown {
    font-family: var(--f-mono);
    font-size: 0.92em;
    color: var(--ink2);
  }

  .empty {
    color: var(--ink3);
  }
</style>
