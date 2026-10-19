<script lang="ts">
  /**
   * 실적 추이(실적 절 · 2026-10-14 개편 — 옛 재무 탭의 실적 추이) — 위 = 미니 차트 2×2(매출 · 영업이익 · 순이익 · 매출총이익률, 기간별 막대),
   * 아래 = 지표 표(행 = 지표, 열 = 기간 — 모든 기간이 빈 지표는 숨김). 연간/분기 전환, 범위·통화·단위가 여럿이면 고르기.
   * 값은 분석 정본 원값(통화·단위 칸 그대로, 환산 없음 — 억·조·B·M 은 자릿수 표기). 막대 높이는 그 차트 안 최대 절댓값 대비 배치일 뿐 값이 아니다.
   * 미니 차트 배치는 TradingView 종목 페이지 Financials 의 2×2 를 빌렸다(값·판정은 우리 서버 것만).
   */
  import type { FinancialsBody } from '../../../data/instrument';
  import { tip } from '../../../shell/tooltip.svelte';
  import Blank from '../../../widgets/state/Blank.svelte';
  import Segmented from '../../../widgets/Segmented.svelte';
  import SourceNote from '../SourceNote.svelte';
  import { basisLabel, fiscalOrder, periodGroupKey, periodGroupLabel } from '../financialView';
  import { kstShort, moneyText, numberText } from '../view';

  let { body, market }: { body: FinancialsBody; market: 'KR' | 'US' } = $props();

  type Period = Record<string, unknown>;
  const periods = $derived((Array.isArray(body.periods.value) ? body.periods.value : []).filter((p): p is Period => typeof p === 'object' && p !== null));
  const groupOptions = $derived([...new Map(periods.map((p) => [periodGroupKey(p), { id: periodGroupKey(p), label: periodGroupLabel(p) }])).values()]);
  let selectedGroup = $state<string | null>(null);
  const activeGroup = $derived(groupOptions.some((g) => g.id === selectedGroup) ? selectedGroup : groupOptions[0]?.id);
  const groupedPeriods = $derived(periods.filter((p) => periodGroupKey(p) === activeGroup));
  const annual = $derived(groupedPeriods.filter((p) => p.period_type === 'ANNUAL').sort(fiscalOrder));
  const quarterly = $derived(groupedPeriods.filter((p) => p.period_type === 'QUARTERLY').sort(fiscalOrder).slice(-4));
  let mode = $state<'ANNUAL' | 'QUARTER'>('ANNUAL');
  const shown = $derived(mode === 'ANNUAL' || !quarterly.length ? annual : quarterly);

  const num = (p: Period, k: string): number | null => (typeof p[k] === 'number' && Number.isFinite(p[k] as number) ? (p[k] as number) : null);

  /** 미니 차트 넷 — 금액 셋 + 비율 하나(서버 값, 화면이 비율을 계산하지 않는다). */
  const MINIS = [
    { key: 'revenue', label: '매출', kind: 'money' },
    { key: 'operating_profit', label: '영업이익', kind: 'money' },
    { key: 'net_income', label: '순이익', kind: 'money' },
    { key: 'gross_margin_pct', label: '매출총이익률', kind: 'pct' },
  ] as const;

  /** 표 행 — 금액(통화 표기) · 비율(%) · 배(x). */
  const ROWS: { key: string; label: string; kind: 'money' | 'pct' | 'x' | 'plain' }[] = [
    { key: 'revenue', label: '매출', kind: 'money' },
    { key: 'operating_profit', label: '영업이익', kind: 'money' },
    { key: 'net_income', label: '순이익', kind: 'money' },
    { key: 'operating_cash_flow', label: '영업현금흐름', kind: 'money' },
    { key: 'free_cash_flow', label: '잉여현금흐름', kind: 'money' },
    { key: 'gross_margin_pct', label: '매출총이익률', kind: 'pct' },
    { key: 'roa_pct', label: 'ROA', kind: 'pct' },
    { key: 'revenue_yoy_pct', label: '매출 증가율', kind: 'pct' },
    { key: 'operating_profit_yoy_pct', label: '영업이익 증가율', kind: 'pct' },
    { key: 'net_income_yoy_pct', label: '순이익 증가율', kind: 'pct' },
    { key: 'debt_ratio_pct', label: '부채비율', kind: 'pct' },
    { key: 'current_ratio_pct', label: '유동비율', kind: 'pct' },
    { key: 'interest_coverage', label: '이자보상 · 현금지급 기준', kind: 'x' },
    { key: 'eps', label: 'EPS', kind: 'plain' },
    { key: 'total_assets', label: '자산총계', kind: 'money' },
    { key: 'total_equity', label: '자본총계', kind: 'money' },
    { key: 'cash_and_equivalents', label: '현금성 자산', kind: 'money' },
  ];
  const rows = $derived(ROWS.filter((r) => shown.some((p) => num(p, r.key) !== null)));
  const hidden = $derived(ROWS.filter((r) => !shown.some((p) => num(p, r.key) !== null)).map((r) => r.label));

  function cell(p: Period, kind: 'money' | 'pct' | 'x' | 'plain', key: string): string {
    const v = num(p, key);
    if (v === null) return '—';
    const unit = typeof p.unit === 'number' && Number.isInteger(p.unit) && p.unit > 0 ? p.unit : null;
    if (kind === 'money') return unit === null ? `${numberText(v)} · 단위 미확인` : unit === 1 ? moneyText(v, typeof p.currency === 'string' ? p.currency : null) : `${numberText(v)} ×${unit}`;
    if (kind === 'pct') return `${v.toFixed(1)}%`;
    if (kind === 'x') return `${v.toFixed(1)}배`;
    return numberText(v);
  }

  const label = (p: Period) => String(p.period ?? p.fiscal_year ?? '—');
  const accountBasis = (p: Period, key: string): string | null => {
    const receipt = p.flow_receipt;
    if (!receipt || typeof receipt !== 'object') return null;
    const fields = (receipt as Period).fields;
    if (!fields || typeof fields !== 'object') return null;
    const flow = (fields as Period)[key];
    return flow && typeof flow === 'object' ? basisLabel((flow as Period).basis) : null;
  };

  /** 미니 차트 한 장의 막대 — 높이 = 그 차트 안 최대 절댓값 대비(배치일 뿐). 음수가 있으면 가운데 선이 0. */
  function bars(key: string) {
    const vals = shown.map((p) => num(p, key));
    const max = Math.max(1e-9, ...vals.map((v) => Math.abs(v ?? 0)));
    const neg = vals.some((v) => (v ?? 0) < 0);
    return { vals, max, neg, has: vals.some((v) => v !== null) };
  }
</script>

{#if periods.length}
  <div class="tools">
    {#if groupOptions.length > 1}<Segmented label="범위·통화·단위" options={groupOptions} value={activeGroup ?? ''} onchange={(v: string) => (selectedGroup = v)} />{/if}
    {#if quarterly.length && annual.length}
      <Segmented label="기간" options={[{ id: 'ANNUAL', label: `연간 ${annual.length}` }, { id: 'QUARTER', label: `분기 ${quarterly.length}` }]} value={mode} onchange={(v: string) => (mode = v as typeof mode)} />
    {/if}
  </div>

  <div class="minis">
    {#each MINIS as m (m.key)}
      {@const b = bars(m.key)}
      <figure class="mini">
        <figcaption>
          <span class="k">{m.label}</span>
          {#if b.has}<b class="tnum">{cell(shown[shown.length - 1], m.kind, m.key)}</b><span class="k">{label(shown[shown.length - 1])}</span>{/if}
        </figcaption>
        {#if b.has}
          <div class="plot" class:neg={b.neg} role="img" aria-label="기간별 {m.label}">
            {#each shown as p, i (label(p))}
              {@const v = b.vals[i]}
              {@const h = v === null ? 0 : (Math.abs(v) / b.max) * (b.neg ? 50 : 100)}
              <span class="slot" use:tip={`${label(p)} ${m.label} ${cell(p, m.kind, m.key)}${m.kind === 'money' ? ` · ${accountBasis(p, m.key) ?? basisLabel(p.income_basis)}` : ''}`}>
                <span
                  class="bar"
                  class:last={i === shown.length - 1}
                  class:minus={v !== null && v < 0}
                  style:height="{h}%"
                  style:bottom={v !== null && v < 0 ? `${(b.neg ? 50 : 0) - h}%` : `${b.neg ? 50 : 0}%`}
                ></span>
                {#if v !== null}<span class="val tnum" class:last={i === shown.length - 1} style:bottom={v < 0 ? `${(b.neg ? 50 : 0) - h}%` : `calc(${(b.neg ? 50 : 0) + h}% + 2px)`} style:transform={v < 0 ? 'translate(-50%, 100%)' : 'translateX(-50%)'}>{cell(p, m.kind, m.key)}</span>{/if}
              </span>
            {/each}
          </div>
          <div class="ticks">{#each shown as p (label(p))}<span>{label(p)}</span>{/each}</div>
        {:else}
          <p class="none">값 없음</p>
        {/if}
      </figure>
    {/each}
  </div>

  <div class="tbl">
    <table>
      <thead>
        <tr><th scope="col"></th>{#each shown as p (label(p))}<th scope="col" class="tnum">{label(p)}<small>손익 {basisLabel(p.income_basis)} / 현금 {basisLabel(p.cash_flow_basis)}</small></th>{/each}</tr>
      </thead>
      <tbody>
        {#each rows as r (r.key)}
          <tr>
            <th scope="row">{r.label}</th>
            {#each shown as p (label(p))}<td class="tnum">{cell(p, r.kind, r.key)}{#if accountBasis(p, r.key)}<small>{accountBasis(p, r.key)}</small>{/if}</td>{/each}
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
  <p class="legend">
    {#if hidden.length}<span use:tip={hidden.join(' · ')}>값 없는 항목 {hidden.length}개 숨김</span>{/if}
    <SourceNote
      lines={[
        `재무제표(${market === 'KR' ? '전자공시' : '미국 SEC'})`,
        body.periods.as_of ? `기준 ${kstShort(body.periods.as_of)}` : null,
        typeof shown[0]?.statement_scope === 'string' ? `범위 ${shown[0].statement_scope === 'CONSOLIDATED' ? '연결' : shown[0].statement_scope}` : null,
        typeof shown[0]?.currency === 'string' ? `통화 ${shown[0].currency}` : null,
      ]}
    />
  </p>
{:else}
  <Blank reason={body.periods.blank_reason} compact />
{/if}

<style>
  .tools {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 16px;
  }

  .minis {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 18px var(--gutter);
    margin-top: 12px;
  }

  @media (max-width: 720px) {
    .minis {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  .mini {
    display: grid;
    gap: 6px;
    min-width: 0;
    margin: 0;
  }

  figcaption {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 8px;
  }

  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  figcaption b {
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
  }

  .plot {
    display: flex;
    align-items: stretch;
    gap: 6px;
    height: 96px;
    margin-top: 16px;
    border-bottom: 1px solid var(--line2);
  }

  .plot.neg {
    border-bottom: 0;
    background: linear-gradient(var(--line2), var(--line2)) center / 100% 1px no-repeat;
  }

  .slot {
    position: relative;
    flex: 1 1 0;
    min-width: 0;
  }

  /* 얇은 막대 + 값(정민님 10-19 시안 — 칸을 채우는 굵은 기둥 금지). */
  .bar {
    position: absolute;
    left: 50%;
    width: 8px;
    transform: translateX(-50%);
    min-height: 1px;
    background: var(--ink3);
  }

  .val {
    position: absolute;
    left: 50%;
    font-family: var(--f-mono);
    font-size: 11px;
    line-height: 1.2;
    color: var(--ink2);
    white-space: nowrap;
  }

  .val.last {
    color: var(--ink);
    font-weight: 600;
  }

  .bar.last {
    background: var(--ink);
  }

  .bar.minus {
    opacity: 0.6;
  }

  .ticks {
    display: flex;
    gap: 6px;
  }

  .ticks span {
    flex: 1 1 0;
    min-width: 0;
    text-align: center;
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .none {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .tbl {
    overflow-x: auto;
    margin-top: 14px;
  }

  table {
    width: 100%;
    min-width: 520px;
    border-collapse: collapse;
    font-size: var(--fs-13);
  }

  th,
  td {
    padding: 6px 4px;
    border-bottom: 1px solid var(--line);
    text-align: right;
    overflow-wrap: anywhere;
  }

  thead th {
    color: var(--ink3);
    font-weight: 500;
  }

  th[scope='row'] {
    text-align: left;
    color: var(--ink2);
    font-weight: 400;
  }

  th small,
  td small {
    display: block;
    font-size: 12px;
    font-weight: normal;
    color: var(--ink3);
    margin-top: 4px;
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px 14px;
    margin-top: 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }
</style>
