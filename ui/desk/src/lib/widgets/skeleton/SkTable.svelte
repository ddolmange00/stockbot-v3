<script module lang="ts">
  export interface SkColumn {
    label: string;
    /** CSS 폭(예: '72px', '30%'). 비우면 남는 폭. */
    width?: string;
    align?: 'start' | 'end';
  }
</script>

<script lang="ts">
  /**
   * 표 골격(§4.6 "표 = 행 높이 줄") — 머리글은 명세의 열 이름(값 아님), 몸통은 행 높이 --row-h 의 골격 행.
   * 좁은 칸에서는 표 안에서만 가로로 밀린다(페이지 가로 넘침 0).
   */
  import LoadingNote from '../state/LoadingNote.svelte';
  import Skeleton from '../state/Skeleton.svelte';

  let {
    columns,
    rows,
    caption,
    rowHeight = null,
    label = null,
    since = null,
  }: {
    columns: SkColumn[];
    rows: number;
    caption: string;
    /** 진행 한 줄의 이름("후보 목록 불러오는 중 · 3초"). */
    label?: string | null;
    /** 요청 시각(없으면 골격이 나타난 시각). */
    since?: number | null;
    /** 몸통 행 높이(값 표의 행이 두 줄이면 그 높이 — 골격과 값의 높이가 같게). 비우면 --row-h. */
    rowHeight?: string | null;
  } = $props();

  const slots = $derived(Array.from({ length: rows }, (_, i) => i));
</script>

<div class="skw">
  <LoadingNote {label} {since} overlay />
<div class="scroll">
  <table aria-busy="true">
    <caption class="visually-hidden">{caption}</caption>
    <colgroup>
      {#each columns as c (c.label)}<col style:width={c.width} />{/each}
    </colgroup>
    <thead>
      <tr>
        {#each columns as c (c.label)}<th scope="col" class:end={c.align === 'end'}>{c.label}</th>{/each}
      </tr>
    </thead>
    <tbody aria-hidden="true">
      {#each slots as i (i)}
        <tr>
          {#each columns as c (c.label)}
            <td class:end={c.align === 'end'} style:height={rowHeight}><Skeleton width={c.align === 'end' ? '64%' : '78%'} height="12px" /></td>
          {/each}
        </tr>
      {/each}
    </tbody>
  </table>
</div>
</div>

<style>
  .skw {
    position: relative;
    min-width: 0;
  }

  .scroll {
    overflow-x: auto;
    min-width: 0;
  }

  table {
    width: 100%;
    min-width: max-content;
    border-collapse: collapse;
    table-layout: fixed;
  }

  th,
  td {
    height: var(--row-h);
    padding: 0 8px;
    text-align: left;
    white-space: nowrap;
    border-bottom: 1px solid var(--line);
  }

  th {
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
  }

  tbody tr:last-child td {
    border-bottom: 0;
  }

  .end {
    text-align: right;
  }
</style>
