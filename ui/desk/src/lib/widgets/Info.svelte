<script lang="ts">
  /**
   * 설명 (i) — 뜻풀이·규칙 같은 긴 설명 문장을 본문 대신 여기에 둔다(2026-09-28 대표님 폰 피드백 "설명이 너무 길다").
   * 마우스 = 올리면 툴팁, 손가락 = 누르면 열고 다시 누르거나 바깥을 누르면 닫힘, 키보드 = 포커스. 값·판정은 싣지 않는다(설명 전용).
   * 보이는 원은 작지만 누르는 영역은 폰에서 40px(가상 요소)로 넓힌다 — 주변 배치는 움직이지 않는다.
   */
  import { tip, toggleTipNow } from '../shell/tooltip.svelte';

  let { text, label }: { text: string; label: string } = $props();
  let node = $state<HTMLButtonElement | null>(null);
  const full = $derived(`${label} — ${text}`);
</script>

<button
  type="button"
  class="info"
  bind:this={node}
  aria-label={full}
  use:tip={text}
  onclick={(e) => {
    e.stopPropagation();
    if (node) toggleTipNow(node, text);
  }}><span aria-hidden="true">i</span></button
>

<style>
  .info {
    position: relative;
    display: inline-grid;
    place-items: center;
    flex: none;
    width: 15px;
    height: 15px;
    margin: 0 2px;
    padding: 0;
    vertical-align: -2px;
    border: 1px solid var(--line2);
    border-radius: 50%;
    font: italic 600 10px / 1 var(--f-sans);
    color: var(--ink3);
    cursor: help;
    transition: color var(--dur-hover) var(--ease);
  }

  .info:hover,
  .info:focus-visible {
    color: var(--ink);
    border-color: var(--ink3);
  }

  @media (pointer: coarse) {
    .info::before {
      content: '';
      position: absolute;
      inset: -13px;
    }
  }
</style>
