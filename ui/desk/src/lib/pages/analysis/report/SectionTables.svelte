<script lang="ts">
  /**
   * 한 절의 배치 표와 빈 것의 원인 줄(`tableParts` 가 나눈 몫) — 절 값(G15 '지금 값')과 리포트 줄이 같은 모양으로 그린다.
   * 표 종류별 그리기는 ReportTable, 원인 말은 레지스트리(glossary-report `causeView` · `reportSay`).
   */
  import type { ReportEvidence } from '../../../data/companyReport';
  import { causeView, reportSay, reportTip } from '../../../glossary-report';
  import { tip } from '../../../shell/tooltip.svelte';
  import { renderOf } from '../../../data/companyReportLayout';
  import ReportTable from './ReportTable.svelte';
  import type { TableParts } from './sectionTables';
  import { wideTable } from './tableRows';

  let {
    parts,
    evidence,
    market,
    columns = 2,
  }: {
    parts: TableParts;
    evidence: ReadonlyMap<string, ReportEvidence>;
    market: 'KR' | 'US';
    /** 표 배치 칸 수 — 이미 반 칸 블록 안이면 1(부르는 쪽이 정한다). */
    columns?: 1 | 2;
  } = $props();

  /**
   * 반 칸에 들어가지 않는 표(그 표의 실제 폭이 칸보다 넓음)는 한 줄 전체로 — 열 수 판정(`wideTable`)은 첫 배치, 이것은 그린 뒤 실제 폭으로 고친다.
   * 넓힌 표는 창이 넓어져도 되돌리지 않는다(표가 칸 사이를 오가며 흔들리지 않게).
   */
  let grown = $state<ReadonlySet<string>>(new Set());
  function measure(node: HTMLElement, id: string) {
    const check = () => {
      if (grown.has(id) || node.classList.contains('wide')) return;
      const grid = node.parentElement;
      if (!grid || getComputedStyle(grid).gridTemplateColumns.split(' ').length < 2) return;
      const table = node.querySelector('table');
      if (table && table.scrollWidth > node.clientWidth + 1) grown = new Set([...grown, id]);
    };
    const ro = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(check);
    ro?.observe(node);
    // 표 자체의 폭도 본다(글꼴 · 값이 늦게 와서 표만 넓어질 때 — 칸 폭은 그대로라 칸 관측만으로는 못 잡는다).
    const table = node.querySelector('table');
    if (table) ro?.observe(table);
    check();
    requestAnimationFrame(check);
    return { destroy: () => ro?.disconnect() };
  }
</script>

<!-- 두 칸 배치(정민님 10-19 "한 행에 두 가지") — 좁은 표는 이웃과 한 줄, 열 많은 표 · 원문 인용은 한 줄 전체. 1100px 이하 한 칸. -->
{#if parts.drawn.length}
  <div class="tables" class:one={columns === 1}>
    {#each parts.drawn as t (t.id)}
      <div class="slot" class:wide={grown.has(t.id) || wideTable(t, renderOf(t.id, t.columns, t.rows).render)} use:measure={t.id}><ReportTable table={t} {evidence} {market} /></div>
    {/each}
  </div>
{/if}

{#if parts.gaps.length > 0 || parts.lost.length > 0 || parts.missingInputs.length > 0}
  <ul class="gaps">
    {#each parts.gaps as g, i (i)}
      <li><span aria-hidden="true">○</span> {g.titles.join(', ')} — <span class:unknown={!g.cause.known} use:tip={g.cause.tip}>{g.cause.text}</span></li>
    {/each}
    {#each parts.lost as title, i (i)}
      <li><span aria-hidden="true">○</span> {title} — <span use:tip={'서버 응답의 이 표가 계약과 달라 화면이 뺌(형식 결함)'}>표를 읽지 못함</span></li>
    {/each}
    {#each parts.missingInputs as inp (inp.id)}
      {@const name = reportSay('input', inp.id)}
      {@const why = inp.cause ? causeView(inp.cause) : null}
      <li>
        <span aria-hidden="true">○</span>
        <span class:unknown={!name.known} use:tip={name.known ? null : reportTip(name)}>{name.text}</span> 없음
        {#if why}· <span class:unknown={!why.known} use:tip={why.tip}>{why.text}</span>{:else}· 원인 없음(서버가 원인을 싣지 않음){/if}
      </li>
    {/each}
  </ul>
{/if}

<style>
  .tables {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    grid-auto-flow: row dense;
    gap: 22px var(--gutter, 32px);
    align-items: start;
  }

  .slot {
    min-width: 0;
  }

  .wide {
    grid-column: 1 / -1;
  }

  @media (max-width: 1100px) {
    .tables {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  .tables.one {
    grid-template-columns: minmax(0, 1fr);
  }

  .gaps {
    display: grid;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .unknown {
    font-family: var(--f-mono);
    font-size: 0.92em;
    color: var(--ink2);
  }
  /* 폰(≤ 760px): 사전에 없는 코드 글자도 13px 아래로 줄이지 않는다. */
  @media (max-width: 760px) {
    .unknown {
      font-size: max(13px, 0.92em);
    }
  }
</style>
