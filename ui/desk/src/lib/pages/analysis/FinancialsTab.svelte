<script lang="ts">
  /**
   * 재무 탭(§5.4 · 2026-09-27 재구성) — 연도별(·분기별) 매출·영업이익·순이익 막대 + 지표 표(행 = 지표, 열 = 기간 — 모든 기간이 빈
   * 지표는 숨김) · 밸류에이션 · 피오트로스키 9항목 체크리스트 · 사업 사실(펼치기). 값은 분석 정본 원값(통화·단위 칸 그대로, 환산
   * 없음 — 억·조·B·M 은 자릿수 표기). 막대 높이는 그 기간들의 최대 절댓값 대비 배치일 뿐 값이 아니다.
   */
  import type { FinancialsBody } from '../../data/instrument';
  import { say } from '../../glossary';
  import { tip } from '../../shell/tooltip.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import Section from '../auto/Section.svelte';
  import SourceNote from './SourceNote.svelte';
  import FinancialComparison from './FinancialComparison.svelte';
  import { analysisPath } from '../../nav';
  import { router } from '../../router.svelte';
  import ValuationInputs from './ValuationInputs.svelte';
  import { basisLabel, financialReason, fiscalOrder, periodGroupKey, periodGroupLabel } from './financialView';
  import { parsePiotroskiEvidence, piotroskiBasisLabel } from '../../data/piotroskiEvidence';
  import { field, kstShort, moneyText, numberText } from './view';

  let { body, market, symbol }: { body: FinancialsBody; market: 'KR' | 'US'; symbol: string } = $props();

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

  const BARS = [
    { key: 'revenue', label: '매출', cls: 'rev' },
    { key: 'operating_profit', label: '영업이익', cls: 'op' },
    { key: 'net_income', label: '순이익', cls: 'ni' },
  ] as const;
  const num = (p: Period, k: string): number | null => (typeof p[k] === 'number' && Number.isFinite(p[k] as number) ? (p[k] as number) : null);
  const barMax = $derived(Math.max(1e-9, ...shown.flatMap((p) => BARS.map((b) => Math.abs(num(p, b.key) ?? 0)))));
  const hasBars = $derived(shown.some((p) => BARS.some((b) => num(p, b.key) !== null)));
  const hasNeg = $derived(shown.some((p) => BARS.some((b) => (num(p, b.key) ?? 0) < 0)));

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

  function cell(p: Period, r: (typeof ROWS)[number]): string {
    const v = num(p, r.key);
    if (v === null) return '—';
    const unit = typeof p.unit === 'number' && Number.isInteger(p.unit) && p.unit > 0 ? p.unit : null;
    if (r.kind === 'money') return unit === null ? `${numberText(v)} · 단위 미확인` : unit === 1 ? moneyText(v, typeof p.currency === 'string' ? p.currency : null) : `${numberText(v)} ×${unit}`;
    if (r.kind === 'pct') return `${v.toFixed(1)}%`;
    if (r.kind === 'x') return `${v.toFixed(1)}배`;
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

  // 밸류에이션(분석 정본 valuation) — 값 있는 칸만.
  const val = $derived(body.valuation.value && typeof body.valuation.value === 'object' ? (body.valuation.value as Period) : null);
  const VAL_ROWS: { key: string; label: string; fmt: (v: number) => string }[] = [
    { key: 'price', label: '기준가', fmt: numberText },
    { key: 'per', label: 'PER', fmt: (v) => `${v.toFixed(1)}배` },
    { key: 'pbr', label: 'PBR', fmt: (v) => `${v.toFixed(2)}배` },
    { key: 'eps', label: 'EPS', fmt: numberText },
    { key: 'bps', label: 'BPS', fmt: numberText },
    { key: 'net_debt', label: '순부채', fmt: numberText },
    { key: 'interest_coverage', label: '이자보상 · 현금지급 기준', fmt: (v) => `${v.toFixed(1)}배` },
  ];
  const valRows = $derived(val ? VAL_ROWS.filter((r) => typeof val[r.key] === 'number') : []);

  // 피오트로스키 9항목.
  const pio = $derived(body.piotroski.value && typeof body.piotroski.value === 'object' ? (body.piotroski.value as Period) : null);
  const pioReading = $derived.by(() => {
    try { return { value: parsePiotroskiEvidence(pio), error: null }; }
    catch (error) { return { value: null, error: error instanceof Error ? error.message : '재무 품질 근거 확인 필요' }; }
  });
  const comps = $derived(pioReading.value?.components ?? []);
  const missingComps = $derived(pioReading.value?.missing ?? new Set<string>());

  const facts = $derived(Array.isArray(body.business_facts.value) ? (body.business_facts.value as unknown[]) : []);
</script>

<div class="stack">
  <FinancialComparison block={body.comparison} />
  <Section id="fin-periods" title="실적 추이">
    {#if periods.length}
      {#if groupOptions.length > 1}<Segmented label="범위·통화·단위" options={groupOptions} value={activeGroup ?? ''} onchange={(v: string) => (selectedGroup = v)} />{/if}
      {#if quarterly.length && annual.length}
        <Segmented label="기간" options={[{ id: 'ANNUAL', label: `연간 ${annual.length}` }, { id: 'QUARTER', label: `분기 ${quarterly.length}` }]} value={mode} onchange={(v: string) => (mode = v as typeof mode)} />
      {/if}
      {#if hasBars}
        <div class="bars" class:neg={hasNeg} role="img" aria-label="기간별 매출·영업이익·순이익 막대">
          {#each shown as p (label(p))}
            <div class="period">
              <div class="cols">
                {#each BARS as b (b.key)}
                  {@const v = num(p, b.key)}
                  {@const h = v === null ? 0 : (Math.abs(v) / barMax) * (hasNeg ? 50 : 100)}
                  <span class="slot" use:tip={`${label(p)} ${b.label} ${cell(p, { key: b.key, label: b.label, kind: 'money' })} · ${accountBasis(p, b.key) ?? basisLabel(p.income_basis)}`}>
                    <span
                      class="bar {b.cls}"
                      class:down={v !== null && v < 0}
                      style:height="{h}%"
                      style:bottom={v !== null && v < 0 ? `${(hasNeg ? 50 : 0) - h}%` : `${hasNeg ? 50 : 0}%`}
                    ></span>
                  </span>
                {/each}
              </div>
              <span class="pl">{label(p)}</span>
            </div>
          {/each}
        </div>
        <p class="legend">
          {#each BARS as b (b.key)}<span class="lg"><i class={b.cls}></i>{b.label}</span>{/each}
          {#if hasNeg}<span class="lg">가운데 선 아래 = 적자</span>{/if}
        </p>
      {/if}
      <table>
        <thead>
          <tr><th scope="col"></th>{#each shown as p (label(p))}<th scope="col" class="tnum">{label(p)}<small>손익 {basisLabel(p.income_basis)} / 현금 {basisLabel(p.cash_flow_basis)}</small></th>{/each}</tr>
        </thead>
        <tbody>
          {#each rows as r (r.key)}
            <tr>
              <th scope="row">{r.label}</th>
              {#each shown as p (label(p))}<td class="tnum">{cell(p, r)}{#if accountBasis(p, r.key)}<small>{accountBasis(p, r.key)}</small>{/if}</td>{/each}
            </tr>
          {/each}
        </tbody>
      </table>
      <p class="legend">
        {#if hidden.length}<span use:tip={hidden.join(' · ')}>값 없는 항목 {hidden.length}개 숨김</span>{/if}
        <SourceNote
          lines={[
            `재무제표(${market === 'KR' ? 'DART' : '미국 SEC'})`,
            body.periods.as_of ? `기준 ${kstShort(body.periods.as_of)}` : null,
            typeof shown[0]?.statement_scope === 'string' ? `범위 ${shown[0].statement_scope === 'CONSOLIDATED' ? '연결' : shown[0].statement_scope}` : null,
            typeof shown[0]?.currency === 'string' ? `통화 ${shown[0].currency}` : null,
          ]}
        />
      </p>
    {:else}
      <Blank reason={body.periods.blank_reason} compact />
    {/if}
  </Section>

  <div class="two">
    <Section id="fin-val" title="밸류에이션">
      {#if valRows.length && val}
        <dl class="read">
          {#each valRows as r (r.key)}<div><dt>{r.label}</dt><dd class="tnum">{r.fmt(val[r.key] as number)}</dd></div>{/each}
        </dl>
        <p class="legend"><SourceNote lines={[typeof val.as_of === 'string' ? `기준 ${kstShort(val.as_of)}` : null, typeof val.pbr_source === 'string' ? `PBR 원천 ${val.pbr_source}` : null]} /></p>
      {:else}
        <Blank reason={body.valuation.blank_reason} compact />
      {/if}
      {#if val}<ValuationInputs valuation={val} />{/if}
    </Section>

    <Section id="fin-pio" title="피오트로스키 9항목">
      {#if pio && comps.length}
        <p class="score">
          <b class="tnum">{pio.f_score ?? '—'}점</b>
          <span class="dim">관측 {pio.coverage ?? '—'}/9항목 · {String(pio.current_period ?? '—')} 대 {String(pio.prior_period ?? '—')}</span>
        </p>
        <ul class="check">
          {#each comps as [code, ok] (code)}
            {@const unseen = missingComps.has(code) || ok === null}
            <li class:ok={!unseen && ok === true} class:no={!unseen && ok === false} class:unseen>
              <span class="mk" aria-hidden="true">{unseen ? '·' : ok ? '✓' : '✗'}</span>
              <span>{say('piotroskiItem', code, code)}</span>
              {#if unseen}<span class="dim">평가 보류 · {financialReason(pioReading.value?.reasons.get(code) ?? null) || '필수 입력 근거 부족'}</span>{/if}
            </li>
          {/each}
        </ul>
        {#if pio.cfo_proxy_used === true}<p class="dim">영업현금흐름 대리값 사용</p>{/if}
        {#if pioReading.value}
          <p class="dim">{piotroskiBasisLabel(pioReading.value.basis)} · 기간 비교 제외 항목은 관측 수에 포함하지 않습니다.</p>
          <SourceNote lines={[`현재 원 판본 ${pioReading.value.currentPin}`, pioReading.value.priorPin ? `직전 원 판본 ${pioReading.value.priorPin}` : '직전 원 판본 별도 보존 없음']} />
        {/if}
      {:else}
        <Blank reason={pioReading.error ?? body.piotroski.blank_reason} compact />
      {/if}
    </Section>
  </div>

  <!-- 선정 품질 축은 종합 탭에만(정본 1곳 §2 — 2026-10-11 감사: 종합·재무에 같은 구획). 여기서는 이동 한 줄. -->
  {#if body.selection_quality}<p class="moved">선정 품질 축 — <a href={router.href(analysisPath(market, symbol, 'overview'))}>종합 탭 →</a></p>{/if}

  {#if facts.length}
    <Section id="fin-biz" title="사업 사실">
      <details class="facts">
        <summary>{String(field(facts[0], 'text') ?? '').slice(0, 120)}{String(field(facts[0], 'text') ?? '').length > 120 ? ' …' : ''} <span class="dim">(원문 {facts.length}건 펼치기)</span></summary>
        {#each facts as f, i (i)}
          <p class="txt">{String(field(f, 'text') ?? '')}</p>
        {/each}
      </details>
    </Section>
  {/if}
</div>

<style>
  .stack {
    display: grid;
    gap: var(--sp-24);
  }

  th small, td small { display: block; font-size: 12px; font-weight: normal; color: var(--ink3); margin-top: 4px; }

  .two {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    gap: var(--sp-24) var(--gutter);
  }

  @media (max-width: 900px) {
    .two {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  .bars {
    display: flex;
    align-items: stretch;
    gap: 14px;
    height: 170px;
    max-width: 720px;
    margin-top: 10px;
    padding-bottom: 20px;
  }

  .period {
    position: relative;
    display: grid;
    flex: 1 1 0;
    min-width: 0;
  }

  .cols {
    display: flex;
    justify-content: center;
    gap: 3px;
    height: 100%;
    border-bottom: 1px solid var(--line2);
  }

  .bars.neg .cols {
    border-bottom: 0;
    background: linear-gradient(var(--line2), var(--line2)) center / 100% 1px no-repeat;
  }

  .slot {
    position: relative;
    flex: 1 1 0;
    max-width: 30px;
    height: 100%;
  }

  .bar {
    position: absolute;
    left: 0;
    right: 0;
    min-height: 1px;
  }

  .bar.down {
    opacity: 0.6;
  }

  /* 계열색 = 무채색 둘 + 강조 하나(2026-10-11 — 보라는 선택·브랜드, 초록은 시스템 정상 전용 §10). */
  .rev {
    background: var(--ink3);
  }

  .op {
    background: var(--ink);
  }

  .ni {
    background: var(--ma-20);
  }

  .pl {
    position: absolute;
    bottom: -18px;
    left: 0;
    right: 0;
    text-align: center;
    font-size: 12px;
    color: var(--ink3);
    white-space: nowrap;
  }

  .legend {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px 14px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .lg {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .lg i {
    display: inline-block;
    width: 9px;
    height: 9px;
  }

  table {
    width: 100%;
    margin-top: 12px;
    border-collapse: collapse;
    font-size: var(--fs-13);
    table-layout: fixed;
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

  .read {
    display: grid;
  }

  .read div {
    display: flex;
    justify-content: space-between;
    padding: 5px 0;
    border-bottom: 1px solid var(--line);
  }

  dt {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  dd {
    font-size: var(--fs-14);
    color: var(--ink);
  }

  .score {
    display: flex;
    align-items: baseline;
    gap: 10px;
  }

  .score b {
    font-size: var(--fs-20);
  }

  .check {
    display: grid;
    margin-top: 6px;
  }

  .check li {
    display: flex;
    gap: 8px;
    align-items: baseline;
    padding: 4px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .mk {
    width: 14px;
    text-align: center;
  }

  .ok .mk {
    color: var(--ok);
  }

  .no .mk {
    color: var(--crit);
  }

  .unseen {
    color: var(--ink3);
  }

  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .facts summary {
    cursor: pointer;
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  .txt {
    margin-top: 8px;
    font-size: var(--fs-14);
    color: var(--ink2);
    white-space: pre-line;
    overflow-wrap: anywhere;
  }

  .moved {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .moved a {
    color: var(--ink2);
  }
</style>
