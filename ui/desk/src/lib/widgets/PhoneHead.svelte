<script lang="ts">
  /**
   * 폰 구획 머리 — 상자 없이 글자 위계로 묶는다(10-27 폰 시안, 정민님 "저런느낌좋아" · 10-26 "구분없이 표로 나열 · 엑셀 보는 줄").
   * `section` = 구획 제목(17px 600, 위 여백 24) + 오른쪽 작은 보조 또는 [전체 ›], `group` = 구획 안 작은 묶음 머리(13px, 가는 위 여백).
   */
  let {
    title,
    aside = null,
    level = 'section',
    more = null,
    onmore,
  }: {
    title: string;
    /** 오른쪽 작은 보조(건수 · 기준) — 없으면 null. */
    aside?: string | null;
    level?: 'section' | 'group';
    /** 오른쪽 이동 글자(예: "전체 89건") — `onmore` 와 함께. */
    more?: string | null;
    onmore?: () => void;
  } = $props();
</script>

<div class="ph-head {level}">
  <span class="t">{title}</span>
  {#if more && onmore}
    <button type="button" class="more press" onclick={onmore}>{more} <span aria-hidden="true">›</span></button>
  {:else if aside}
    <span class="a tnum">{aside}</span>
  {/if}
</div>

<style>
  .ph-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 12px;
    min-width: 0;
  }

  .section {
    padding: 24px 0 8px;
  }

  .section .t {
    font-size: 17px;
    font-weight: 600;
    color: var(--ink);
  }

  .group {
    padding: 14px 0 2px;
  }

  .group .t {
    font-size: 13px;
    font-weight: 600;
    color: var(--ink2);
  }

  .t {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .a {
    flex: 0 0 auto;
    font-size: 13px;
    color: var(--ink3);
    white-space: nowrap;
  }

  .group .a {
    font-size: 12px;
  }

  .more {
    flex: 0 0 auto;
    padding: 4px 0 4px 8px;
    border: 0;
    background: none;
    font: inherit;
    font-size: 14px;
    color: var(--ink2);
    cursor: pointer;
    white-space: nowrap;
  }
</style>
