<script lang="ts">
  /**
   * 폰 목록 한 행 — 제목이 곧 내용인 행(뉴스 · 공시 · 일정 · 사건 제목)용 `PhoneRow` 짝(정민님 2026-10-26 폰 문법: 큰 제목 + 회색 한 줄 |
   * 오른쪽 작은 값). PhoneRow 의 이름은 한 줄 말줄임이라 문장 제목을 자르므로, 여기서는 제목 · 회색 줄이 줄을 바꾼다(자르지 않음).
   * 그 밖의 값(원천 · 해석 · 종목)은 행에 두지 않고 `onopen` 이 여는 시트 · 모달에 둔다. 모든 페이지가 같이 쓰는 공용 부품(목록 문법을 바꾸면 PhoneRow 와 함께 이것만 바꾼다).
   */
  let {
    title,
    line = null,
    lineTone = 'plain',
    aside = null,
    value = null,
    valueTone = null,
    label = null,
    onopen,
  }: {
    /** 제목(문장) — 줄을 바꾼다. */
    title: string;
    /** 회색 한 줄(시각 · 종류 · 종목) — 넘치면 줄을 바꾼다. */
    line?: string | null;
    /** `accent` = 오늘 행동할 일 한 색, `plain` = 회색. */
    lineTone?: 'accent' | 'plain';
    /** 오른쪽 작은 글(시각 · 중요도). */
    aside?: string | null;
    /** 오른쪽 숫자(있을 때만). */
    value?: string | null;
    /** 등락 색(상승 빨강 · 하락 파랑) — 등락이 아닌 값은 null. */
    valueTone?: 'up' | 'down' | null;
    /** 화면 낭독용 이름(없으면 제목). */
    label?: string | null;
    /** 누르면 세부(시트 · 모달) — 없으면 누를 수 없는 행. */
    onopen?: () => void;
  } = $props();
</script>

{#snippet body()}
  <span class="left">
    <span class="title">{title}</span>
    {#if line}<span class="line" class:accent={lineTone === 'accent'}>{line}</span>{/if}
  </span>
  {#if value !== null || aside}
    <span class="right">
      {#if value !== null}<span class="value tnum" class:up={valueTone === 'up'} class:down={valueTone === 'down'}>{value}</span>{/if}
      {#if aside}<span class="aside tnum">{aside}</span>{/if}
    </span>
  {/if}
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
    min-height: 56px;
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

  .title {
    font-size: 16px;
    font-weight: 500;
    line-height: 1.4;
    word-break: keep-all;
    overflow-wrap: anywhere;
  }

  .line {
    font-size: 14px;
    line-height: 1.4;
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .line.accent {
    color: var(--pt-ink);
    font-weight: 600;
  }

  .value {
    font-size: 17px;
    font-weight: 600;
    white-space: nowrap;
  }

  .value.up {
    color: var(--up);
  }

  .value.down {
    color: var(--down);
  }

  .aside {
    font-size: 13px;
    color: var(--ink3);
    white-space: nowrap;
  }
</style>
