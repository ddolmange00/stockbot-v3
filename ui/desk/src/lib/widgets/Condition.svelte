<script lang="ts">
  /**
   * 러너 조건 문자열 한 개(미진입 행의 빠진 조건 — `CODE{…}: 설명`)를 사유 사전 말로(`conditionView`). 원 코드 · 생산자 설명은 툴팁,
   * 사전에 없는 조건은 원문 그대로 흐린 고정폭(숨기지 않음). 결함 사유(관문 결함 등 · 심각도 critical)는 경고 색.
   */
  import { headClause } from '../blank';
  import { conditionView, reasonByCode, CONDITION_OWNERS } from '../reasons.svelte';
  import { tip } from '../shell/tooltip.svelte';

  /** `short` = 사전 말의 머리(첫 ' — ' 앞)만 글자로, 문장 전체는 툴팁(좁은 칸 · 판단 경로). */
  let { text, short = false }: { text: string; short?: boolean } = $props();

  const view = $derived(conditionView(text));
  const cut = $derived(short ? headClause(view.text) : { head: view.text, tip: null });
  const tipText = $derived([cut.tip, view.tip].filter(Boolean).join('\n') || null);
  const loud = $derived.by(() => {
    const code = /^[A-Z][A-Z0-9_]*/.exec(text.trim())?.[0];
    return code ? reasonByCode(code, CONDITION_OWNERS)?.severity === 'critical' : false;
  });
</script>

<span class="cond" class:unknown={!view.known} class:loud use:tip={tipText}>{cut.head}</span>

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
