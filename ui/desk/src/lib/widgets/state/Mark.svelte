<script lang="ts">
  /**
   * 상태 표지 — 낡음·없음·원천 문제를 값 하나에 붙는 작은 점 하나로(§4.6, 2026-09-27 대표님 "주의 문구가 사방에 너무 많아").
   * 사유 전문은 마우스를 올리거나(툴팁) 누르거나(손가락) 키보드 포커스로 본다. 글자 칩·띠를 카드마다 되풀이하지 않는다.
   * 정직성은 그대로: 표지가 붙은 값은 호출 쪽이 흐리게 두고, 없는 값은 0 이 아니라 "—"(또는 `text`)로 둔다.
   * - tone: warn = 낡음(STALE)·원천 문제 · muted = 값 없음·생산자 없음·마감 · crit = 손상 · observe = 상태가 아니라 역할 —
   *   러너가 읽지 않는 관측·연구 블록(채운 무채색 점, `ObserveMark` 가 씀). muted 의 빈 원은 '값 없음'이라 쓰지 않는다.
   * - `text` 가 있으면 점 옆에 흐린 짧은 말(예: "없음")을 붙인다 — 칸이 값 대신 이 표지만 보일 때.
   * 스크린리더는 `label`(무엇) + 사유를 한 문장으로 읽는다.
   * - `passive` = 누를 수 있는 칸(지수 칸·테이프 항목 등 단추) 안에 넣을 때 — 단추 안 단추를 만들지 않게 점만 그리고, 사유는
   *   그 칸의 툴팁·접근 이름이 싣는다(호출 쪽 책임).
   */
  import { tip, toggleTipNow } from '../../shell/tooltip.svelte';

  let {
    reason,
    tone = 'warn',
    label = null,
    text = null,
    passive = false,
  }: { reason: string; tone?: 'warn' | 'muted' | 'crit' | 'observe'; label?: string | null; text?: string | null; passive?: boolean } = $props();

  let node = $state<HTMLButtonElement | null>(null);
  const full = $derived(label ? `${label} — ${reason}` : reason);
</script>

{#if passive}
  <span class="mk passive tone-{tone}" class:with-text={text !== null} aria-hidden="true">
    <span class="dot"></span>
    {#if text !== null}<span class="t">{text}</span>{/if}
  </span>
{:else}
<button
  type="button"
  class="mk tone-{tone}"
  class:with-text={text !== null}
  bind:this={node}
  aria-label={full}
  use:tip={full}
  onclick={(e) => {
    e.stopPropagation();
    if (node) toggleTipNow(node, full);
  }}
>
  <span class="dot" aria-hidden="true"></span>
  {#if text !== null}<span class="t" aria-hidden="true">{text}</span>{/if}
</button>
{/if}

<style>
  .mk {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex: none;
    min-width: 14px;
    min-height: 14px;
    padding: 0;
    vertical-align: middle;
    border-radius: 999px;
    color: var(--ink3);
    cursor: help;
  }

  .mk.passive {
    cursor: inherit;
  }

  /* 손가락: 보이는 점은 그대로, 누르는 영역만 가상 요소로 40px 가까이 넓힌다(배치 불변). */
  @media (pointer: coarse) {
    .mk:not(.passive) {
      position: relative;
    }

    .mk:not(.passive)::before {
      content: '';
      position: absolute;
      inset: -13px;
    }
  }

  .mk.with-text {
    padding-right: 2px;
  }

  .dot {
    width: 6px;
    height: 6px;
    margin: 0 4px;
    border-radius: 50%;
    background: currentColor;
  }

  .tone-warn .dot {
    background: var(--warn);
  }

  .tone-crit .dot {
    background: var(--crit);
  }

  /* 관측 = 채운 무채색 점(역할 표지 — 경고색도, 값 없음의 빈 원도 아니다). */
  .tone-observe .dot {
    background: var(--ink3);
  }

  /* 값 없음 = 속이 빈 원(값이 아니라 공백이라는 표지 — ContractGap 과 같은 모양). */
  .tone-muted .dot {
    background: transparent;
    border: 1px solid var(--ink3);
  }

  .t {
    font-size: var(--fs-12);
    line-height: 1;
    color: var(--ink3);
    white-space: nowrap;
  }

  .mk:hover .t,
  .mk:focus-visible .t {
    color: var(--ink2);
  }
</style>
