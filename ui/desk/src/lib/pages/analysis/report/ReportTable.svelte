<script lang="ts">
  /**
   * 리포트 표 하나(plan/impl/COMPANY-REPORT.md §1-1 `report_layout.v1`) — 그리기 종류(배치의 `render`)마다 한 모양으로 그린다:
   * PERIOD_GRID(기간 가로 · 추정 열 흐림) · SCENARIO(약세 · 기본 · 강세, 기본 열 강조) · STATS(라벨 → 값, 값 열 하나면 머리 줄 없음) ·
   * MATRIX(민감도 격자, r0 · c0 = 기본 가정 칸 강조, 축 값은 묶음의 행·열 라벨) · LIST(항목 행, 행 이름이 첫 칸).
   *
   * - 수 칸은 근거 `value` · `unit` · `decimals` 로 그린다(`cellNumber.ts`): 금액 행은 한 행 한 배율(배율은 행 이름 옆), 그 밖은 칸마다 단위.
   *   값이 없는 옛 문서 · 글 칸은 근거 `display` 그대로(리포트 문장과 같은 모양은 툴팁에). 칸 종류(열 → 행 → 표)는 정렬과 배율 대상을 정한다.
   *   글 칸의 코드 조각은 사전 말로(칸 종류 `disclosure_category` = 공시 커널 범주 — 데스크 공용 사전 `disclosureCategory`). 근거 단위가 칸 종류와 맞지 않으면 "단위 불일치"를 단다(값은 그대로).
   * - 근거 칸은 올리면 라벨·등급·출처 요약, 누르면 표 아래 한 줄에 근거 칩을 펼친다. 빈칸은 원인(사전 말 · 툴팁에 생산자 설명) — 한 행에서
   *   같은 원인이 이어지면 한 칸으로 합친다. 빌더가 만들지 못한 표(`blank`)는 격자 없이 원인 한 줄.
   * - 등급: 표의 근거가 전부 D 면 표 머리에 "우리 가정" 한 번, 섞여 있으면 D 칸마다 "가정". C 칸은 늘 "이해관계 출처" 표지.
   * - 폰(≤ 760px, 2026-10-26): 항목 표(LIST — 공시 · 관계 · 위험 요인 원문)는 한 행 = 한 묶음(행 이름 한 줄 + "칸 이름 값" 줄, 가로 스크롤 없음),
   *   기간 · 시나리오 · 격자 · 통계 표는 행 이름 칸을 왼쪽에 고정하고 값 칸만 가로로 민다(어느 행인지 놓치지 않게). 값 · 칸은 데스크와 같다.
   */
  import type { ReportCell, ReportEvidence, ReportTableData } from '../../../data/companyReport';
  import { cellKindOf, numericKind, periodColumn, renderOf, unitFits, type Render } from '../../../data/companyReportLayout';
  import { causeView, evidenceLabel, reportSay, reportTip, statedParts, textParts } from '../../../glossary-report';
  import { tip } from '../../../shell/tooltip.svelte';
  import { cellNumber, moneyScale, scaledMoney, type MoneyScale } from './cellNumber';
  import EvidenceChip from './EvidenceChip.svelte';
  import { splitRows } from './tableRows';

  let { table, evidence, market }: { table: ReportTableData; evidence: ReadonlyMap<string, ReportEvidence>; market: 'KR' | 'US' } = $props();

  const uid = $props.id();
  const currency = $derived(market === 'US' ? ('USD' as const) : ('KRW' as const));
  let picked = $state<string | null>(null);

  const kind = $derived(renderOf(table.id, table.columns, table.rows));
  /** 값 있는 행 · 값 없는 행 묶음(원인별 한 줄 — `tableRows.ts`). */
  const split = $derived(splitRows(table, kind.render));
  const blank = $derived(table.blank ? causeView(table.blank) : null);
  const evidenceIds = $derived(table.rows.flatMap((r) => r.cells.flatMap((c) => (c.evidence_id === null ? [] : [c.evidence_id]))));
  const allAssumed = $derived(evidenceIds.length > 0 && evidenceIds.every((id) => evidence.get(id)?.grade === 'D'));

  /** 그리기 종류마다의 격자 모양. */
  interface GridSpec {
    header: boolean;
    rowLabel: boolean;
    colLabel: (c: { id: string; label: string }) => string;
    colTip: (c: { id: string; label: string }) => string | null;
    colClass: (c: { id: string; label: string }, i: number) => string;
    cellClass: (rowId: string, colId: string) => string;
    rowClass: (rowId: string) => string;
  }

  const plain = () => '';

  function periodGrid(): GridSpec {
    const firstEstimate = table.columns.findIndex((c) => periodColumn(c.id)?.estimate === true);
    return {
      header: true,
      rowLabel: true,
      colLabel: (c) => c.label,
      colTip: (c) => (periodColumn(c.id)?.estimate ? '추정 — 컨센서스 평균(실적 아님)' : null),
      colClass: (c, i) => [periodColumn(c.id)?.estimate ? 'est' : '', i === firstEstimate && i > 0 ? 'cut' : ''].join(' '),
      cellClass: (_r, colId) => {
        const i = table.columns.findIndex((c) => c.id === colId);
        return [periodColumn(colId)?.estimate ? 'est' : '', i === firstEstimate && i > 0 ? 'cut' : ''].join(' ');
      },
      rowClass: plain,
    };
  }

  function scenario(): GridSpec {
    return {
      header: true,
      rowLabel: true,
      colLabel: (c) => {
        const t = reportSay('scenario', c.id);
        return t.known ? t.text : c.label;
      },
      colTip: (c) => (c.id === 'base' ? '기본 시나리오' : null),
      colClass: (c) => (c.id === 'base' ? 'base' : ''),
      cellClass: (_r, colId) => (colId === 'base' ? 'base' : ''),
      rowClass: plain,
    };
  }

  function stats(): GridSpec {
    const single = table.columns.length === 1 && table.columns[0].id === 'value';
    return { header: !single, rowLabel: true, colLabel: (c) => c.label, colTip: () => null, colClass: plain, cellClass: plain, rowClass: plain };
  }

  function matrix(): GridSpec {
    return {
      header: true,
      rowLabel: true,
      colLabel: (c) => c.label,
      colTip: (c) => (c.id === 'c0' ? '기본 가정' : null),
      colClass: (c) => (c.id === 'c0' ? 'axis0' : ''),
      cellClass: (rowId, colId) => (rowId === 'r0' && colId === 'c0' ? 'core' : rowId === 'r0' || colId === 'c0' ? 'cross' : ''),
      rowClass: (rowId) => (rowId === 'r0' ? 'axis0' : ''),
    };
  }

  /** 행 이름이 그 행의 어느 글 칸과 같으면(공시 제목 등) 이름 칸을 빼고 칸만 보인다. */
  function labelRepeats(): boolean {
    return (
      table.rows.length > 0 &&
      table.rows.every((r) => r.cells.some((c) => c.evidence_id !== null && evidence.get(c.evidence_id)?.display === r.label))
    );
  }

  function listing(): GridSpec {
    // 고객 · 공급사 관계 칸은 미장 10-K 원문 인용(~700자)까지 담는다 — 읽을 만한 폭으로 줄바꿈(말줄임 없음).
    // 위험 요인(10-K Item 1A · 사업보고서)도 원문 발췌 — 구분 · 제목은 읽을 만한 폭, 출처 문서는 작게(정민님 10-19 "난잡하지 않게").
    const quote = (_r: string, colId: string) =>
      (table.id === 'relations' && colId === 'relation') || (table.id === 'risk_factors' && colId === 'excerpt')
        ? 'quote'
        : table.id === 'risk_factors' && (colId === 'category' || colId === 'title')
          ? 'label'
          : table.id === 'risk_factors' && colId === 'source'
            ? 'src'
            : '';
    return { header: true, rowLabel: !labelRepeats(), colLabel: (c) => c.label, colTip: () => null, colClass: plain, cellClass: quote, rowClass: plain };
  }

  function specOf(render: Render): GridSpec {
    switch (render) {
      case 'PERIOD_GRID':
        return periodGrid();
      case 'SCENARIO':
        return scenario();
      case 'STATS':
        return stats();
      case 'MATRIX':
        return matrix();
      case 'LIST':
        return listing();
    }
  }

  const spec = $derived(specOf(kind.render));

  /** 한 행의 칸 — 칸이 열보다 적으면 남는 열은 원인 있는 "칸 없음". 빈칸은 '—'(원인은 툴팁 — 정민님 10-19, 칸마다 같은 말 금지). */
  type Segment = { cell: ReportCell; colId: string };

  function segments(cells: ReportCell[]): Segment[] {
    return table.columns.map((col, i) => ({
      cell: cells[i] ?? {
        evidence_id: null,
        blank: { code: 'CELL_ABSENT', detail: `칸 없음 — 열 ${table.columns.length}개에 칸 ${cells.length}개(묶음 표 모양 그대로)` },
      },
      colId: col.id,
    }));
  }

  /** 묶음 줄의 툴팁 — 원인 설명 + 묶인 항목. */
  function groupTip(g: { cause: { code: string; detail: string | null }; details: string[] }): string {
    const why = causeView(g.cause);
    return [why.tip, ...g.details].filter(Boolean).join(' · ');
  }

  function evidenceTip(e: ReportEvidence, drawn: string | null): string {
    const g = reportSay('gradeMeaning', e.grade);
    const shown = drawn !== null && drawn !== e.display ? ` · 리포트 표기 ${e.display}` : '';
    return `${evidenceLabel(e).text}${shown} · 등급 ${e.grade}${g.known ? ` ${g.text}` : ''} · ${e.source} — 누르면 근거`;
  }

  /** 금액 행의 배율 하나(그 행 금액 칸의 가장 큰 절댓값) — 행 이름 칸이 없으면 배율을 보일 곳이 없어 칸마다 `display`. */
  function rowScale(rowId: string, cells: ReportCell[]): MoneyScale | null {
    if (!spec.rowLabel) return null;
    const values = cells.flatMap((c, i) => {
      const e = c.evidence_id === null ? undefined : evidence.get(c.evidence_id);
      const col = table.columns[i];
      return e && col && scaledMoney(e, cellKindOf(table.id, rowId, col.id), currency) ? [e.value] : [];
    });
    return moneyScale(values, currency);
  }

  /** 열 머리 정렬 — 그 열의 칸 종류(열 → 첫 행 → 표)가 숫자면 오른쪽. 종류를 모르는 기간·격자 열도 숫자다. */
  function colNumeric(colId: string): boolean {
    const k = cellKindOf(table.id, table.rows[0]?.id ?? '', colId);
    return k === null ? kind.render !== 'LIST' : numericKind(k, null);
  }

  function pick(id: string): void {
    picked = picked === id ? null : id;
  }
  /** 날짜 · 날짜 범위 값(YYYY-MM-DD 또는 YYYY-MM-DD – YYYY-MM-DD, 그 밖의 글 없음) — 칸에서 줄을 바꾸지 않는다. 판정 아님, 표시 줄바꿈만. */
  const DAY = /^\d{4}-\d{2}-\d{2}(\s*[–~-]\s*\d{4}-\d{2}-\d{2})?$/;
</script>

<figure class="rt" aria-labelledby="{uid}-title">
  <figcaption class="head">
    <span class="title" id="{uid}-title">{table.title}</span>
    {#if allAssumed && !blank}<span class="mark" use:tip={'이 표의 값은 우리 가정(D 등급) — 가정 표·평가 방법으로 코드가 계산'}>우리 가정</span>{/if}
    {#if !kind.known}<span class="mark" use:tip={'데스크가 옮겨 둔 배치 판에 없는 표 — 칸 모양으로 그림'}>배치 밖 표</span>{/if}
  </figcaption>

  {#if blank}
    <p class="gap"><span aria-hidden="true">○</span> <span class:unknown={!blank.known} use:tip={blank.tip}>{blank.text}</span></p>
  {:else if table.rows.length === 0}
    <p class="gap"><span aria-hidden="true">○</span> 해당 항목 없음 <span class="sub">— 입력은 있으나 이 표에 들어갈 항목이 없음</span></p>
  {:else if split.rows.length > 0}
    <div class="scroll">
      <table class="grid" class:stats={kind.render === 'STATS'} class:matrix={kind.render === 'MATRIX'} class:list={kind.render === 'LIST'}>
        {#if spec.header}
          <thead>
            <tr>
              {#if spec.rowLabel}<th scope="col" class="corner"></th>{/if}
              {#each table.columns as c, i (c.id)}
                <th scope="col" class="col {spec.colClass(c, i)}" class:num={colNumeric(c.id)} use:tip={spec.colTip(c)}>{spec.colLabel(c)}</th>
              {/each}
            </tr>
          </thead>
        {/if}
        <tbody>
          {#each split.rows as row (row.id)}
            {@const scale = rowScale(row.id, row.cells)}
            <tr class={spec.rowClass(row.id)}>
              {#if spec.rowLabel}<th scope="row" class="rowh">{@render words(row.label, 'value')}{#if scale}<span class="unit">{scale.label}</span>{/if}</th>{/if}
              {#each segments(row.cells) as seg (seg.colId)}
                {@render cellView(seg, row.id, scale)}
              {/each}
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}

  {#each split.empty as g (g.cause.code)}
    {@const why = causeView(g.cause)}
    <p class="gap"><span aria-hidden="true">○</span> <span use:tip={groupTip(g)}>값 없음 {g.labels.length}항목 · <span class:unknown={!why.known}>{why.text}</span></span></p>
  {/each}

  {#if table.note && !blank && split.rows.length > 0}<p class="note">{table.note}</p>{/if}

  {#if picked}
    <div class="pick" id="{uid}-pick" aria-live="polite">
      {#key picked}<EvidenceChip id={picked} {evidence} fixed />{/key}
    </div>
  {/if}
</figure>

{#snippet words(display: string, vocab: 'category' | 'value')}
  {#each statedParts(display) as seg, j (j)}
    {#if seg.stated}<b class="stated" use:tip={'공시에 적힌 값'}>{seg.text}</b>{:else}
      {#each textParts(seg.text, vocab) as part, i (i)}
        {#if part.code !== null && !part.known}
          <span class="unknown" use:tip={reportTip(reportSay('cause', part.code))}>{part.text}</span>
        {:else if part.code !== null}
          <span use:tip={part.note}>{part.text}</span>
        {:else}{part.text}{/if}
      {/each}
    {/if}
  {/each}
{/snippet}

{#snippet cellView(seg: Segment, rowId: string, scale: MoneyScale | null)}
  {@const c = seg.cell}
  {@const k = cellKindOf(table.id, rowId, seg.colId)}
  {@const col = table.columns.find((x) => x.id === seg.colId)}
  {@const dl = spec.header && col ? spec.colLabel(col) : null}
  {#if c.blank}
    {@const why = causeView(c.blank)}
    <td class="cell blank {spec.cellClass(rowId, seg.colId)}" class:num={k !== null ? numericKind(k, null) : kind.render !== 'LIST'} data-l={dl}>
      <span use:tip={why.tip && why.tip !== why.text ? `${why.text} — ${why.tip}` : why.text}>—</span>
    </td>
  {:else if c.evidence_id !== null}
    {@const id = c.evidence_id}
    {@const e = evidence.get(id) ?? null}
    {#if e === null}
      <td class="cell {spec.cellClass(rowId, seg.colId)}" data-l={dl}><span class="unknown" use:tip={`근거 목록에 없는 id — ${id}`}>{id}</span></td>
    {:else}
      {@const numeric = numericKind(k, e.unit)}
      {@const drawn = numeric ? cellNumber(e, k, currency, scale) : null}
      {@const misfit = k !== null && !unitFits(k, e.unit, market)}
      <td class="cell {spec.cellClass(rowId, seg.colId)}" class:num={numeric} class:day={DAY.test(e.display)} data-l={dl}>
        <button
          type="button"
          class="cv"
          class:tnum={numeric}
          aria-expanded={picked === id}
          aria-controls="{uid}-pick"
          onclick={() => pick(id)}
          use:tip={evidenceTip(e, drawn)}
        >
          {#if numeric}{drawn ?? e.display}{:else}{@render words(e.display, k === 'disclosure_category' ? 'category' : 'value')}{/if}
        </button>
        {#if e.grade === 'C'}<span class="mark" use:tip={'C 등급 — 이해관계 출처(분쟁 당사자·옹호 단체·공매도 리서치)'}>이해관계 출처</span>{/if}
        {#if e.grade === 'D' && !allAssumed}<span class="mark" use:tip={'D 등급 — 우리 가정'}>가정</span>{/if}
        {#if misfit && k !== null}<span class="mark" use:tip={`칸은 ${reportSay('cellKind', k).text}, 근거 단위는 ${reportSay('unit', e.unit).text} — 배치 계약과 다름(값은 그대로)`}>단위 불일치</span>{/if}
      </td>
    {/if}
  {/if}
{/snippet}

<style>
  .rowh .unit {
    margin-left: 6px;
    color: var(--ink3);
    font-size: 0.85em;
    font-weight: 400;
  }

  .rt {
    display: grid;
    gap: 4px;
    margin: 0;
    min-width: 0;
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 8px;
  }

  .title {
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink2);
  }

  .mark {
    font-size: var(--fs-12);
    color: var(--ink3);
    margin-left: 4px;
    white-space: nowrap;
  }

  .gap {
    font-size: var(--fs-13);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .sub {
    font-size: var(--fs-12);
  }

  .scroll {
    overflow-x: auto;
    min-width: 0;
  }

  .grid {
    border-collapse: collapse;
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .grid th,
  .grid td {
    padding: 3px 10px 3px 0;
    border-bottom: 1px solid var(--line);
    vertical-align: baseline;
    text-align: left;
  }

  .grid thead th {
    border-bottom-color: var(--line2);
    font-size: var(--fs-12);
    font-weight: 400;
    color: var(--ink3);
    white-space: nowrap;
  }

  .rowh {
    font-weight: 400;
    color: var(--ink2);
    min-width: 8em;
    overflow-wrap: anywhere;
  }

  .stats .rowh {
    padding-right: 16px;
  }

  /* break-word = 칸 최소 폭을 줄이지 않는다(anywhere 는 줄여서 폰에서 날짜가 "202 / 5- / 10-" 로 쪼개졌다, 10-25) — 넘치면 .scroll 이 가로로 민다. */
  .cell {
    overflow-wrap: break-word;
  }

  /* 날짜 칸은 하이픈에서 끊지 않는다(폰에서 "2025- / 10-31" 로 쪼개지던 것). */
  .cell.day {
    white-space: nowrap;
  }

  /* 원문 인용 칸 — 좁은 열로 쪼개지지 않게 칸에 최소 폭, 한 줄이 너무 길지 않게 안쪽 글에 최대 폭(표 칸의 max-width 는 자동 배치가
     무시한다). 줄바꿈만, 말줄임 없음. */
  .cell.quote {
    min-width: 18em;
    line-height: 1.45;
  }

  .cell.quote .cv {
    display: block;
    max-width: 44em;
  }

  .cell.label {
    min-width: 9em;
    max-width: 16em;
    line-height: 1.45;
  }

  .cell.src {
    min-width: 8em;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .stated {
    font-weight: 600;
    color: var(--ink);
  }

  .num {
    text-align: right;
    white-space: nowrap;
  }

  .blank {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .cv {
    padding: 0;
    font: inherit;
    color: inherit;
    text-align: inherit;
    overflow-wrap: anywhere;
  }

  .cv:hover,
  .cv[aria-expanded='true'] {
    text-decoration: underline dotted;
    text-underline-offset: 3px;
  }

  /* PERIOD_GRID: 추정 열 흐림, 실적과 추정 사이 선. */
  .est {
    color: var(--ink2);
  }

  .cut {
    border-left: 1px solid var(--line2);
    padding-left: 10px;
  }

  /* SCENARIO: 기본 열. */
  .base {
    font-weight: 600;
  }

  /* MATRIX: 기본 가정 행·열은 굵게, 가운데 칸은 잉크 + 밑줄. */
  .axis0 {
    color: var(--ink);
    font-weight: 600;
  }

  .matrix .cross {
    color: var(--ink);
  }

  .matrix .cell:not(.cross):not(.core) {
    color: var(--ink2);
  }

  .core {
    font-weight: 600;
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 4px;
  }

  .unknown {
    font-family: var(--f-mono);
    font-size: 0.92em;
    color: var(--ink2);
  }

  .note {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .pick {
    min-width: 0;
  }

  @media (max-width: 760px) {
    .title {
      font-size: 15px;
    }

    .mark,
    .sub,
    .note,
    .gap,
    .blank,
    .cell.src {
      font-size: 13px;
    }

    .unknown {
      font-size: max(13px, 0.92em);
    }

    .rowh .unit {
      font-size: 13px;
    }

    .grid {
      font-size: 14px;
    }

    .grid th,
    .grid td {
      padding: 8px 12px 8px 0;
    }

    .grid thead th {
      font-size: 13px;
    }

    /* 기간 · 시나리오 · 격자 · 통계: 행 이름 칸 고정. */
    .grid:not(.list) .rowh,
    .grid:not(.list) .corner {
      position: sticky;
      left: 0;
      z-index: 1;
      min-width: 6.5em;
      max-width: 9em;
      background: var(--bg);
    }

    /* 항목 표: 한 행 = 한 묶음. */
    .list,
    .list tbody,
    .list tr {
      display: block;
    }

    .list thead {
      display: none;
    }

    .list tr {
      padding: 10px 0;
      border-bottom: 1px solid var(--line);
    }

    .list td,
    .list .rowh {
      display: block;
      min-width: 0;
      max-width: none;
      padding: 2px 0;
      border: 0;
      text-align: left;
      white-space: normal;
    }

    .list .rowh {
      font-size: 15px;
      font-weight: 600;
      color: var(--ink);
    }

    .list td[data-l]::before {
      content: attr(data-l);
      margin-right: 6px;
      font-size: 13px;
      font-weight: 400;
      color: var(--ink3);
    }

    .list .cell.quote,
    .list .cell.label {
      min-width: 0;
      max-width: none;
    }

    .list .cell.quote .cv {
      max-width: none;
    }
  }
</style>
