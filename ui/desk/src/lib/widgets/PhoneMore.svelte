<script lang="ts">
  /** 폰 목록 끝 "N건 더 보기 ›" 한 줄 — 첫 화면은 앞 몇 줄만, 나머지는 시트 · 세부 페이지(10-27 폰 시안). */
  let { text, onclick }: { text: string; onclick: () => void } = $props();
</script>

<button type="button" class="ph-more press" {onclick}><span>{text}</span><span aria-hidden="true">›</span></button>

<style>
  .ph-more {
    display: flex;
    align-items: center;
    justify-content: space-between;
    width: 100%;
    min-height: 48px;
    padding: 0;
    border: 0;
    border-bottom: 1px solid var(--line);
    background: none;
    font: inherit;
    font-size: 14px;
    color: var(--ink2);
    cursor: pointer;
  }
</style>
