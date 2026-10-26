<script lang="ts">
  /**
   * 폰 목록 한 행 — 한 항목 한 생각(정민님 2026-10-26 "모바일은 화면이 작으니 모든 정보를 조밀조밀 보여줄 필요가 없을거같다 눈만 아프고
   * 전달도 안되더라"). 왼쪽 = 큰 이름(+ 옆 작은 보조) · 그 아래 회색 한 줄(지금 상태), 오른쪽 = 큰 숫자 하나 · 그 아래 작은 한 줄.
   * 그 밖의 값(근거 칸 · 원천 · 시각 · 보조 숫자)은 행에 두지 않고 `onopen` 이 여는 시트 · 세부 페이지에 둔다. 숫자 색은 등락에만.
   * 꿀종목 폰 시안 A(https://claude.ai/artifact/RDQU3gMVoWYJLWQJFRFZ7x) — 목록 문법을 바꾸면 이 부품 하나만 바꾼다.
   */
  import type { Snippet } from 'svelte';

  let {
    title,
    aside = null,
    line = null,
    lineTone = 'plain',
    value = null,
    valueTone = null,
    note = null,
    label = null,
    onopen,
    trail,
  }: {
    /** 큰 이름(종목명 · 항목 이름). */
    title: string;
    /** 이름 옆 작은 보조(코드 · 시장) — 없으면 null. */
    aside?: string | null;
    /** 회색 한 줄(지금 상태) — 한 줄을 넘으면 말줄임. */
    line?: string | null;
    /** `accent` = 오늘 행동할 일(후보 · 경보) 한 색, `plain` = 회색. */
    lineTone?: 'accent' | 'plain';
    /** 오른쪽 큰 숫자 하나(이미 화면 말로 만든 글자). */
    value?: string | null;
    /** 등락 색(한국 관례: 상승 빨강 · 하락 파랑) — 등락이 아닌 숫자는 null. */
    valueTone?: 'up' | 'down' | null;
    /** 큰 숫자 아래 작은 한 줄. */
    note?: string | null;
    /** 화면 낭독용 이름(없으면 title). */
    label?: string | null;
    /** 누르면 세부(시트 · 페이지) — 없으면 누를 수 없는 행. */
    onopen?: () => void;
    /** 오른쪽 숫자 대신 놓을 것(작은 표지 · 단추) — 드물게. */
    trail?: Snippet;
  } = $props();
</script>

{#snippet body()}
  <span class="left">
    <span class="head">
      <span class="title">{title}</span>
      {#if aside}<span class="aside tnum">{aside}</span>{/if}
    </span>
    {#if line}<span class="line" class:accent={lineTone === 'accent'}>{line}</span>{/if}
  </span>
  <span class="right">
    {#if trail}
      {@render trail()}
    {:else}
      {#if value !== null}<span class="value tnum" class:up={valueTone === 'up'} class:down={valueTone === 'down'}>{value}</span>{/if}
      {#if note}<span class="note">{note}</span>{/if}
    {/if}
  </span>
{/snippet}

{#if onopen}
  <button type="button" class="row press" aria-label={label ?? title} onclick={onopen}>{@render body()}</button>
{:else}
  <div class="row">{@render body()}</div>
{/if}

<style>
  .row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 16px;
    width: 100%;
    /* 격자 · 묶음 칸 안에서도 긴 줄이 값을 화면 밖으로 밀지 않게(말줄임은 왼쪽 칸이 맡는다). */
    min-width: 0;
    min-height: 68px;
    padding: 12px 0;
    border: 0;
    border-bottom: 1px solid var(--line);
    background: none;
    color: var(--ink);
    text-align: left;
    font: inherit;
  }

  button.row {
    cursor: pointer;
  }

  .left,
  .right {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .left {
    flex: 1 1 auto;
  }

  .right {
    flex: 0 0 auto;
    align-items: flex-end;
    text-align: right;
  }

  .head {
    display: flex;
    align-items: baseline;
    gap: 8px;
    min-width: 0;
  }

  .title {
    font-size: 17px;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .aside {
    flex: 0 0 auto;
    font-size: 13px;
    color: var(--ink3);
  }

  .line {
    font-size: 14px;
    color: var(--ink3);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .line.accent {
    color: var(--pt-ink);
    font-weight: 600;
  }

  .value {
    font-size: 18px;
    font-weight: 600;
    white-space: nowrap;
  }

  .value.up {
    color: var(--up);
  }

  .value.down {
    color: var(--down);
  }

  .note {
    font-size: 13px;
    color: var(--ink3);
    white-space: nowrap;
  }
</style>
