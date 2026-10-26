<script lang="ts">
  /**
   * 실적·밸류 절 위 두 줄(정민님 10-19 "같은 숫자가 세 번 — 한 사실 한 곳, 피오트로스키 위로"):
   *   1줄 = 실적 추이(매출 · 영업이익 · 순이익 묶음 막대, [연간 · 분기]) | 피오트로스키 9항목(3×3).
   *   2줄 = 재무제표 표 하나(행 = 계정, 열 = 기간, [연간 · 분기 · TTM]) — 옛 연간 표와 '최근 네 회계분기 · TTM' 표를 합쳤다 | `aside`
   *         (부르는 쪽이 밸류에이션 · 컨센서스를 넣는다 — 정민님 10-19 "표 오른쪽이 텅 빔"). 1100px 이하면 위아래.
   * 기간 이름 = 회사 회계연도(FY2027 Q1) + 덮는 달력 달(26.02–04, 서버 영수증 날짜가 있을 때만). 빈칸 = '—', 서버 사유는 그 칸 툴팁.
   * 값은 서버 것만(financialsModel) — 비율·합계를 화면이 만들지 않는다.
   * 폰(≤ 760px, 2026-10-26 — 맨 최근 연도 열이 화면 밖으로 잘리고 계정 이름 칸이 같이 밀려 나가던 것): 재무제표는 최근 두 기간만 + [전체 N기간
   * 보기] = 그 자리에서 같은 표 전부(계정 이름 칸 고정, 맨 최근 기간이 보이게 오른쪽 끝에서 시작 · 옆으로 밀어 지난 기간). 시트가 아니라 제자리 —
   * 시트 유리 바탕 위 고정 칸은 상자처럼 떠 보였다. 피오트로스키 9항목은 점수 한 행 → 누르면 시트에 9항목.
   */
  import type { Snippet } from 'svelte';
  import type { FinancialsBody } from '../../../data/instrument';
  import { parseFinancialComparison } from '../../../data/financialComparison';
  import { tip } from '../../../shell/tooltip.svelte';
  import Blank from '../../../widgets/state/Blank.svelte';
  import ObserveMark from '../../../widgets/state/ObserveMark.svelte';
  import Segmented from '../../../widgets/Segmented.svelte';
  import Sheet from '../../../shell/Sheet.svelte';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import { viewport } from '../../../shell/viewport.svelte';
  import FinancialProof from '../FinancialProof.svelte';
  import SourceNote from '../SourceNote.svelte';
  import { periodGroupKey, periodGroupLabel } from '../financialView';
  import { annualCols, cellOf, cellText, groupFor, quarterCols, rowsOf, STATEMENT_ROWS, ttmCol, type FinView, type PeriodCol } from '../financialsModel';
  import { kstShort } from '../view';
  import EarningsBars from './EarningsBars.svelte';
  import PiotroskiBlock from './PiotroskiBlock.svelte';

  let {
    body,
    market,
    aside,
    elsewhere = new Set<string>(),
  }: {
    body: FinancialsBody;
    market: 'KR' | 'US';
    aside?: Snippet;
    /** 연간 보기에서 다른 표(리포트 재무상태표 · 이익의 질 — 5개 연도)가 값으로 그리는 계정 — 여기서는 빼고 한 곳에만(정민님 10-19). */
    elsewhere?: ReadonlySet<string>;
  } = $props();

  /** 분기 열 수(막대 · 표 같은 수). */
  const QUARTERS = 6;

  const all = $derived(rowsOf(body.periods.value));
  const groupOptions = $derived([...new Map(all.map((p) => [periodGroupKey(p), { id: periodGroupKey(p), label: periodGroupLabel(p) }])).values()]);
  let pickedGroup = $state<string | null>(null);
  const activeGroup = $derived(groupOptions.some((g) => g.id === pickedGroup) ? (pickedGroup as string) : (groupOptions[0]?.id ?? ''));
  const rows = $derived(all.filter((p) => periodGroupKey(p) === activeGroup));

  const comparison = $derived.by(() => {
    try {
      return parseFinancialComparison(body.comparison.value);
    } catch {
      return null;
    }
  });
  const group = $derived(groupFor(comparison, rows));

  const annual = $derived(annualCols(rows));
  const quarters = $derived(quarterCols(rows, group, QUARTERS));
  const ttm = $derived(ttmCol(rows, group));

  // 실적 추이 = [연간 · 분기].
  let trendView = $state<'ANNUAL' | 'QUARTER'>('ANNUAL');
  const trendMode = $derived<'ANNUAL' | 'QUARTER'>(trendView === 'QUARTER' && quarters.length ? 'QUARTER' : annual.length ? 'ANNUAL' : 'QUARTER');
  const trendCols = $derived(trendMode === 'ANNUAL' ? annual : quarters);

  // 재무제표 = [연간 · 분기 · TTM].
  let tableView = $state<FinView>('ANNUAL');
  const viewOptions = $derived(
    [
      annual.length ? { id: 'ANNUAL' as const, label: '연간' } : null,
      quarters.length ? { id: 'QUARTER' as const, label: '분기' } : null,
      ttm ? { id: 'TTM' as const, label: 'TTM' } : null,
    ].filter((o): o is { id: FinView; label: string } => o !== null),
  );
  const view = $derived<FinView>(viewOptions.some((o) => o.id === tableView) ? tableView : (viewOptions[0]?.id ?? 'ANNUAL'));
  const cols = $derived<PeriodCol[]>(view === 'ANNUAL' ? annual : view === 'QUARTER' ? quarters : ttm ? [ttm] : []);
  const shownRows = $derived(view === 'ANNUAL' ? STATEMENT_ROWS.filter((r) => !elsewhere.has(r.key)) : STATEMENT_ROWS);
  const table = $derived(
    shownRows.map((r) => ({ r, cells: cols.map((c) => cellOf(view, c, r, group)) })).filter(({ cells }) => cells.some((x) => x.value !== null)),
  );
  const hidden = $derived(shownRows.filter((r) => !table.some((t) => t.r.key === r.key) && cols.some((c) => cellOf(view, c, r, group).reason !== null)).map((r) => r.label));
  /**
   * 맨 위 한 줄(정민님 10-19 "레포트처럼") — 가장 최근 연간 열의 매출(전년 대비) · 영업이익 · 순이익. 서버 값을 옮겨 잇기만(판정 없음).
   */
  const finding = $derived.by(() => {
    const c = annual.at(-1);
    if (!c) return null;
    const row = (key: string) => STATEMENT_ROWS.find((r) => r.key === key);
    const val = (key: string) => {
      const r = row(key);
      return r ? cellOf('ANNUAL', c, r, group).value : null;
    };
    const money = (key: string) => {
      const v = val(key);
      return v === null ? null : cellText('money', v, c.currency, c.unit);
    };
    const yoy = val('revenue_yoy_pct');
    const parts = [
      money('revenue') ? `매출 ${money('revenue')}${yoy !== null ? `(${yoy > 0 ? '+' : ''}${yoy.toFixed(1)}%)` : ''}` : null,
      money('operating_profit') ? `영업이익 ${money('operating_profit')}` : null,
      money('net_income') ? `순이익 ${money('net_income')}` : null,
    ].filter((x): x is string => x !== null);
    return parts.length ? `${c.label} ${parts.join(' · ')}` : null;
  });
  const headTip = (c: PeriodCol) => [c.span, c.basis].filter(Boolean).join(' · ') || null;

  const phone = $derived(viewport.narrow);
  /** 폰 본문에 보일 기간 수(최근부터) — 나머지는 시트의 전체 표. */
  const PHONE_COLS = 2;
  let stmtAll = $state(false);
  let pioOpen = $state(false);
  /** 전체 기간 표를 펼치면 맨 최근 기간(오른쪽 끝)이 보이게. */
  function toEnd(node: HTMLElement, on: boolean) {
    if (on) requestAnimationFrame(() => (node.scrollLeft = node.scrollWidth));
  }
  /** 피오트로스키 점수 행(생산자 값 그대로 — f_score · coverage). */
  const pioScore = $derived.by(() => {
    const v = body.piotroski.value;
    if (!v || typeof v !== 'object') return null;
    const o = v as Record<string, unknown>;
    return { score: typeof o.f_score === 'number' ? o.f_score : null, coverage: typeof o.coverage === 'number' ? o.coverage : null };
  });
</script>

{#snippet stmtTable(from: number, sticky: boolean)}
  <div class="tbl" class:sticky use:toEnd={sticky && phone}>
    <table>
      <thead>
        <tr>
          <th scope="col"><span class="sr">계정</span></th>
          {#each cols.slice(from) as c (c.key)}<th scope="col" class="tnum" use:tip={headTip(c)}>{c.label}{#if c.months}<span class="mo">{c.months}</span>{/if}</th>{/each}
        </tr>
      </thead>
      <tbody>
        {#each table as { r, cells } (r.key)}
          <tr>
            <th scope="row">{r.label}</th>
            {#each cells.slice(from) as x, i (cols[from + i].key)}
              {@const why = [x.reason, x.method].filter(Boolean).join(' · ') || null}
              <td class="tnum" class:nil={x.value === null} use:tip={why}>{cellText(r.kind, x.value, cols[from + i].currency, cols[from + i].unit)}</td>
            {/each}
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{/snippet}

{#if all.length}
  {#if groupOptions.length > 1}
    <div class="tools"><Segmented label="범위·통화·단위" options={groupOptions} value={activeGroup} onchange={(v: string) => (pickedGroup = v)} /></div>
  {/if}

  {#if finding}<h3 class="finding">{finding}</h3>{/if}
  <div class="row1">
    <section class="trend" aria-labelledby="fin-trend">
      <header>
        <h3 id="fin-trend" class="sub first">실적 추이</h3>
        {#if annual.length && quarters.length}
          <Segmented label="실적 추이 기간" options={[{ id: 'ANNUAL', label: '연간' }, { id: 'QUARTER', label: '분기' }]} value={trendMode} onchange={(v: string) => (trendView = v as typeof trendView)} />
        {/if}
      </header>
      <EarningsBars cols={trendCols} view={trendMode} {group} />
    </section>
    {#if phone}
      <!-- 폰: 점수 한 행 — 9항목 격자(3×3 이 폰에서 칸마다 두 줄로 접히던 것)는 시트에. -->
      <div class="pio-row">
        <PhoneRow
          title="피오트로스키 9항목"
          line={pioScore?.coverage !== null && pioScore?.coverage !== undefined ? `관측 ${pioScore.coverage}/9 · 누르면 9항목` : '누르면 9항목 · 보류 사유'}
          value={pioScore?.score !== null && pioScore?.score !== undefined ? `${pioScore.score}/9` : null}
          onopen={() => (pioOpen = true)}
        />
      </div>
      <Sheet open={pioOpen} onclose={() => (pioOpen = false)} label="피오트로스키 9항목" head={pioHead}>
        <div class="sb"><PiotroskiBlock {body} {rows} /></div>
      </Sheet>
    {:else}
    <section class="pio" aria-labelledby="fin-pio">
      <header><h3 id="fin-pio" class="sub first">피오트로스키 9항목</h3></header>
      <PiotroskiBlock {body} {rows} />
    </section>
    {/if}
  </div>

  <div class="row2">
  <section class="stmt" aria-labelledby="fin-stmt">
    <header>
      <h3 id="fin-stmt" class="sub">재무제표</h3>
      {#if viewOptions.length > 1}<Segmented label="재무제표 기간" options={viewOptions} value={view} onchange={(v: FinView) => (tableView = v)} />{/if}
      {#if view !== 'ANNUAL'}<ObserveMark code={comparison?.authority ?? null} label="재무제표 분기 · TTM" />{/if}
    </header>
    {#if table.length && phone && cols.length > PHONE_COLS}
      {#if stmtAll}{@render stmtTable(0, true)}{:else}{@render stmtTable(cols.length - PHONE_COLS, false)}{/if}
      <button type="button" class="all press" aria-expanded={stmtAll} onclick={() => (stmtAll = !stmtAll)}>
        {stmtAll ? `최근 ${PHONE_COLS}기간만 보기` : `전체 ${cols.length}기간 보기`}
        <svg class:up={stmtAll} width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6 9l6 6 6-6" /></svg>
      </button>
    {:else if table.length}
      {@render stmtTable(0, phone)}
    {:else}
      <Blank reason={view === 'ANNUAL' ? body.periods.blank_reason : body.comparison.blank_reason} compact />
    {/if}
    <p class="legend">
      {#if hidden.length}<span use:tip={hidden.join(' · ')}>값 없는 항목 {hidden.length}개 숨김</span>{/if}
      <SourceNote
        lines={[
          `재무제표(${market === 'KR' ? '전자공시' : '미국 SEC'})`,
          body.periods.as_of ? `기준 ${kstShort(body.periods.as_of)}` : null,
          periodGroupLabel(rows[0] ?? {}),
          market === 'KR' ? '국장 기간 행은 보고 시작 · 끝 날짜를 싣지 않음 — 달력 달 표기 없음' : null,
          comparison ? `분기 · TTM 계산 기준 ${kstShort(comparison.pit_cutoff)}` : null,
          body.comparison.health ? `분기 · TTM 원천 상태 ${body.comparison.health}` : null,
          body.comparison.note,
          comparison ? '통화 간 환산 · EPS · 잔액 합산 없음 · 계산 충족은 투자 적합성이나 진입 자격이 아님' : null,
        ]}
      />
    </p>
    {#if comparison && view !== 'ANNUAL'}<FinancialProof {comparison} />{/if}
  </section>
  {#if aside}<div class="aside">{@render aside()}</div>{/if}
  </div>
{:else}
  <Blank reason={body.periods.blank_reason} compact />
  {#if aside}<div class="aside alone">{@render aside()}</div>{/if}
{/if}

{#snippet pioHead()}<h3 class="sh">피오트로스키 9항목</h3>{/snippet}

<style>
  .tools {
    margin-bottom: 8px;
  }

  .finding {
    margin: 0 0 14px;
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
    text-wrap: balance;
  }

  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 14px;
    margin: 14px 0 8px;
  }

  .sub {
    margin: 0;
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
  }

  /* 1줄 = 막대 | 피오트로스키. 좁으면 위아래. */
  .row1 {
    display: grid;
    grid-template-columns: minmax(0, 1.25fr) minmax(0, 1fr);
    gap: 0 var(--gutter, 32px);
    align-items: start;
  }

  .row1 header {
    margin-top: 0;
  }

  @media (max-width: 900px) {
    .row1 {
      grid-template-columns: minmax(0, 1fr);
      gap: 18px;
    }
  }

  .row1 > section,
  .stmt,
  .aside {
    min-width: 0;
  }

  /* 2줄 = 재무제표(약 60%) | 밸류에이션 · 컨센서스(약 40%). 좁으면 위아래. */
  .row2 {
    display: grid;
    grid-template-columns: minmax(0, 3fr) minmax(0, 2fr);
    gap: 0 var(--gutter, 32px);
    align-items: start;
    margin-top: 18px;
    padding-top: 2px;
    border-top: 1px solid var(--line);
  }

  .row2:not(:has(.aside)) {
    grid-template-columns: minmax(0, 1fr);
  }

  @media (max-width: 1100px) {
    .row2 {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  .aside.alone {
    margin-top: 12px;
  }

  .tbl {
    max-width: 100%;
    overflow-x: auto;
  }

  table {
    border-collapse: collapse;
    font-size: var(--fs-13);
  }

  th,
  td {
    padding: 5px 8px;
    border-bottom: 1px solid var(--line);
    text-align: right;
    white-space: nowrap;
  }

  thead th {
    font-weight: 500;
    color: var(--ink2);
  }

  /* 기간 머리 = 회계 기간 위, 덮는 달력 달 아래(머리만 두 줄 — 칸은 한 줄). */
  .mo {
    display: block;
    font-size: 11px;
    color: var(--ink3);
    font-weight: 400;
  }

  th[scope='row'] {
    padding-left: 0;
    text-align: left;
    font-weight: 400;
    color: var(--ink2);
  }

  td {
    color: var(--ink);
  }

  td.nil {
    color: var(--ink3);
  }

  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px 14px;
    margin: 6px 0 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  /* 폰 — 계정 칸 고정(옆으로 밀어도 계정 이름이 남는다) · 글자 13px 이상 · 전체 보기 한 줄 · 시트. */
  .sticky th[scope='row'] {
    position: sticky;
    left: 0;
    z-index: 1;
    padding-right: 10px;
    background: var(--bg);
  }

  .all {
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
    font-size: 15px;
    color: var(--ink);
    cursor: pointer;
  }

  .all svg {
    color: var(--ink3);
  }

  .pio-row {
    margin-top: 4px;
    border-top: 1px solid var(--line);
  }

  .sh {
    margin: 0;
    padding: 0 4px 4px;
    font-size: 18px;
    font-weight: 700;
    color: var(--ink);
  }

  .sb {
    padding: 0 16px 24px;
    min-width: 0;
  }

  .all svg.up {
    transform: rotate(180deg);
  }

  @media (max-width: 760px) {
    /* 종목분석 절의 "표는 내용 폭" 규칙(.sections table)보다 앞서게 — 폰에서는 화면 폭을 다 쓴다. */
    .tbl table {
      width: 100%;
      max-width: none;
      font-size: 14px;
    }

    th,
    td {
      padding: 8px 6px;
    }

    .mo,
    .legend {
      font-size: 13px;
    }

    .finding {
      font-size: 16px;
    }
  }
</style>
