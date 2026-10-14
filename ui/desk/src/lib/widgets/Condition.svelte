<script lang="ts">
  /**
   * 러너 조건 문자열 한 개(미진입 행의 빠진 조건 — `CODE{…}: 설명`)를 사유 사전 말로(`conditionView`). 원 코드 · 생산자 설명은 툴팁,
   * 사전에 없는 조건은 원문 그대로 흐린 고정폭(숨기지 않음). 결함 사유(관문 결함 등 · 심각도 critical)는 경고 색.
   */
  import { conditionView, reasonByCode, CONDITION_OWNERS } from '../reasons.svelte';
  import { tip } from '../shell/tooltip.svelte';

  let { text }: { text: string } = $props();

  const view = $derived(conditionView(text));
  const loud = $derived.by(() => {
    const code = /^[A-Z][A-Z0-9_]*/.exec(text.trim())?.[0];
    return code ? reasonByCode(code, CONDITION_OWNERS)?.severity === 'critical' : false;
  });
</script>

<span class="cond" class:unknown={!view.known} class:loud use:tip={view.tip}>{view.text}</span>

<style>
  .unknown {
    font-family: var(--f-mono);
    font-size: 0.92em;
    color: var(--ink2);
  }

  .loud {
    color: var(--warn);
    font-weight: 600;
  }
</style>
