<script lang="ts">
  /**
   * 폰 목록 한 행 — 한 항목 한 생각(정민님 2026-10-26 "모바일은 화면이 작으니 모든 정보를 조밀조밀 보여줄 필요가 없을거같다 눈만 아프고
   * 전달도 안되더라"). 왼쪽 = 이름(+ 옆 작은 보조) · 그 아래 회색 한 줄(지금 상태), 오른쪽 = 숫자 하나(의미 색) · 그 아래 작은 한 줄.
   * 그 밖의 값(근거 칸 · 원천 · 시각 · 보조 숫자)은 행에 두지 않고 `onopen` 이 여는 시트 · 세부 페이지에 둔다.
   * 10-27 폰 시안(https://claude.ai/artifact/QrpNi2Xivxubr1QpPtZ2mv, 정민님 "저런느낌좋아"): 행 높이 56px 대로 조밀하게(68px 행이
   * 지표 8개를 화면 두 장으로 늘렸다), 앞 원(`lead` — 종목 코드 머리글) · 이름과 숫자 사이 작은 그림(`visual` — 위치 트랙 · 막대).
   * 구획은 상자 대신 `PhoneHead`(굵은 제목 · 작은 묶음 머리) 와 가는 선으로 나눈다. 목록 문법을 바꾸면 이 부품 하나만 바꾼다.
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
    noteTone = null,
    label = null,
    lead = null,
    onopen,
    visual,
    trail,
  }: {
    /** 이름(종목명 · 항목 이름). */
    title: string;
    /** 이름 옆 작은 보조(코드 · 시장) — 없으면 null. */
    aside?: string | null;
    /** 회색 한 줄(지금 상태) — 한 줄을 넘으면 말줄임. */
    line?: string | null;
    /** `accent` = 오늘 행동할 일(후보 · 경보) 한 색, `plain` = 회색. */
    lineTone?: 'accent' | 'plain';
    /** 오른쪽 숫자 하나(이미 화면 말로 만든 글자). */
    value?: string | null;
    /** 의미 색(한국 관례: 상승 · 매수 · 유리 빨강 / 하락 · 매도 · 불리 파랑) — 색이 뜻이 없는 숫자는 null. */
    valueTone?: 'up' | 'down' | null;
    /** 숫자 아래 작은 한 줄. */
    note?: string | null;
    /** 작은 줄의 의미 색(값과 다른 뜻의 등락 — 체결 줄의 실현손익) — 없으면 회색. */
    noteTone?: 'up' | 'down' | null;
    /** 화면 낭독용 이름(없으면 title). */
    label?: string | null;
    /** 앞 원 안 짧은 글자(종목 코드 · 티커 머리글) — 목록이 종목일 때만. */
    lead?: string | null;
    /** 누르면 세부(시트 · 페이지) — 없으면 누를 수 없는 행. */
    onopen?: () => void;
    /** 이름과 숫자 사이 작은 그림(위치 트랙 · 진행 막대) — 폭 84px. */
    visual?: Snippet;
    /** 오른쪽 숫자 대신 놓을 것(작은 표지 · 단추) — 드물게. */
    trail?: Snippet;
  } = $props();
</script>

{#snippet body()}
  {#if lead}<span class="lead mono" aria-hidden="true">{lead}</span>{/if}
  <span class="left">
    <span class="head">
      <span class="title">{title}</span>
      {#if aside}<span class="aside tnum">{aside}</span>{/if}
    </span>
    {#if line}<span class="line" class:accent={lineTone === 'accent'}>{line}</span>{/if}
  </span>
  {#if visual}<span class="vis">{@render visual()}</span>{/if}
  <span class="right">
    {#if trail}
      {@render trail()}
    {:else}
      {#if value !== null}<span class="value tnum" class:up={valueTone === 'up'} class:down={valueTone === 'down'}>{value}</span>{/if}
      {#if note}<span class="note" class:up={noteTone === 'up'} class:down={noteTone === 'down'}>{note}</span>{/if}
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
    align-items: center;
    gap: 12px;
    width: 100%;
    /* 격자 · 묶음 칸 안에서도 긴 줄이 값을 화면 밖으로 밀지 않게(말줄임은 왼쪽 칸이 맡는다). */
    min-width: 0;
    min-height: 58px;
    padding: 9px 0;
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

  .lead {
    display: flex;
    flex: 0 0 38px;
    align-items: center;
    justify-content: center;
    width: 38px;
    height: 38px;
    overflow: hidden;
    border-radius: 50%;
    background: var(--s2);
    font-size: var(--fs-12);
    font-weight: 600;
    letter-spacing: 0.02em;
    color: var(--ink2);
    white-space: nowrap;
  }

  .left,
  .right {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .left {
    flex: 1 1 auto;
  }

  .vis {
    display: flex;
    flex: 0 0 84px;
    align-items: center;
    min-width: 0;
  }

  .right {
    flex: 0 0 auto;
    align-items: flex-end;
    text-align: right;
  }

  /* 그림이 있는 행끼리 트랙이 같은 세로줄에 서게 숫자 칸 폭을 맞춘다. */
  .vis + .right {
    min-width: 76px;
  }

  .head {
    display: flex;
    align-items: baseline;
    gap: 6px;
    min-width: 0;
  }

  .title {
    font-size: 16px;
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
    font-size: 13px;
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

  .note {
    font-size: 13px;
    color: var(--ink3);
    white-space: nowrap;
  }

  .note.up {
    color: var(--up);
  }

  .note.down {
    color: var(--down);
  }
</style>
