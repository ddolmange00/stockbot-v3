<script lang="ts">
  /**
   * 계좌 성장 곡선(AC3) — 2026-09-27 대표님 "선만 있고 정보가 없다 — 국장·미장 똑같은 차트가 나올 리가 없다".
   * 국장 = 원화 계좌 NAV(원) · 미장 = USD 계좌 NAV(달러) — 각자 그 통화로, 환산 없음(서버 `curve.markets`).
   * 합산 = 원화 환산 NAV(표시용 — 환율이 쓸 수 있는 날만 값, 없는 날은 선이 끊긴다).
   * 위 한 줄 = 시작 · 현재 · 최고 · 최저 · 기간 변화(서버 `stats` — 값 있는 날만). 곡선에 올리면 그 날 값 · 전일 대비(서버 `change`).
   * 입금·출금·환전을 뺀 곡선은 생산자가 없어 기간 변화는 수익률이 아니다 — 작은 표지의 툴팁으로만 적는다.
   */
  import LineChart from '../../components/LineChart.svelte';
  import type { Curve, CurveStats } from '../../data/stage6';
  import { say } from '../../glossary';
  import { tradeDay } from '../../format';
  import Mark from '../../widgets/state/Mark.svelte';
  import Term from '../../widgets/Term.svelte';
  import {
    VIEW_WORD,
    amountText,
    basisSummary,
    chartPoints,
    convertedDays,
    decimalDirection,
    fracPct,
    gapSummary,
    marketDays,
    signedAmount,
    type AccountView,
    type CurveDay,
  } from './view';

  let { curve, view, gapReason }: { curve: Curve; view: AccountView; gapReason: string | null } = $props();

  const basisWord = (code: string) => say('curveBasis', code, code);

  /** 보기에 맞는 곡선 — 시장 = 그 시장 통화, 합산 = 원화 환산. 옛 서버(시장별 없음)면 null. */
  const picked = $derived.by((): { days: CurveDay[]; stats: CurveStats | null; currency: string; blank: string | null } | null => {
    if (view === 'ALL') return { days: convertedDays(curve.points), stats: curve.stats, currency: 'KRW', blank: curve.blank_reason };
    const m = curve.markets?.[view] ?? null;
    if (m === null) return null;
    return { days: marketDays(m.points), stats: m.stats, currency: m.currency, blank: m.blank_reason };
  });

  const unit = (currency: string) => (currency === 'KRW' ? '원' : currency);
  const fmt = (currency: string) => (v: number) => amountText(String(currency === 'KRW' ? Math.round(v) : Number(v.toFixed(2))), currency);
  const tickFmt = (currency: string) => (v: number) =>
    currency === 'KRW'
      ? Math.abs(v) >= 100_000_000
        ? `${(v / 100_000_000).toLocaleString('ko-KR', { maximumFractionDigits: 2 })}억`
        : v.toLocaleString('ko-KR', { maximumFractionDigits: 0 })
      : v.toLocaleString('en-US', { maximumFractionDigits: 2 });
  const deltaFmt = (currency: string) => (v: number) => signedAmount(String(currency === 'KRW' ? Math.round(v) : Number(v.toFixed(2))), currency).replace(/^-/, '−');

  const flowNote = $derived(
    `입금·출금·환전을 빼지 않은 변화 — 수익률이 아님${curve.flow_adjusted_blank_reason ? ` · ${curve.flow_adjusted_blank_reason}` : ''}`,
  );
</script>

{#if picked === null}
  <p class="none">
    <Mark tone="muted" text="시장별 곡선 없음" label="시장별 성장 곡선" reason={gapReason ?? '이 서버 판본은 시장별 곡선(curve.markets)을 보내지 않음'} />
  </p>
{:else}
  {@const p = picked}
  {@const s = p.stats}
  {@const gaps = gapSummary(p.days)}
  {@const bases = basisSummary(p.days, basisWord)}
  <div class="curve">
    {#if s}
      <dl class="stats">
        <div><dt>시작 <span class="d">{tradeDay(s.start.date)}</span></dt><dd class="tnum">{amountText(s.start.value, p.currency)}</dd></div>
        <div><dt>현재 <span class="d">{tradeDay(s.last.date)}</span></dt><dd class="tnum strong">{amountText(s.last.value, p.currency)}</dd></div>
        <div><dt>최고 <span class="d">{tradeDay(s.high.date)}</span></dt><dd class="tnum">{amountText(s.high.value, p.currency)}</dd></div>
        <div><dt>최저 <span class="d">{tradeDay(s.low.date)}</span></dt><dd class="tnum">{amountText(s.low.value, p.currency)}</dd></div>
        <div>
          <dt>기간 변화 <Mark tone="muted" label="기간 변화" reason={flowNote} /></dt>
          <dd class="tnum dir-{decimalDirection(s.change)}">
            {signedAmount(s.change, p.currency)}{#if s.change_pct !== null}{' · '}{fracPct(s.change_pct)}{:else if s.change_pct_blank_reason} <Mark tone="muted" label="변화율" reason={s.change_pct_blank_reason} />{/if}
          </dd>
        </div>
      </dl>
    {/if}
    <LineChart
      series={[{ id: view, label: `${VIEW_WORD[view]} NAV`, points: chartPoints(p.days, basisWord), tone: 'ink', format: fmt(p.currency), deltaFormat: deltaFmt(p.currency) }]}
      height={200}
      yFormat={fmt(p.currency)}
      yTickFormat={tickFmt(p.currency)}
      xFormat={tradeDay}
      baseline={s ? Number(s.start.value) : null}
      label={view === 'ALL' ? '원화 환산 계좌 NAV 일별(표시용)' : `${VIEW_WORD[view]} 계좌 NAV 일별(${unit(p.currency)})`}
      empty={p.blank ?? '값 있는 날 없음'}
    />
    <p class="foot">
      <span>{p.days.length}일 · {view === 'ALL' ? '원화 환산(표시용)' : `${unit(p.currency)} — 환산 없음`}</span>
      {#if bases.length}<Mark tone="muted" text="출처" label="곡선 값의 출처" reason={bases.join(' · ')} />{/if}
      {#if gaps.count}<Mark tone="warn" text="값 없는 날 {gaps.count}" label="값 없는 날" reason={gaps.reasons.join(' · ')} />{/if}
      {#if view === 'ALL'}<Mark tone="muted" text="표시용" label="원화 환산" reason="두 계좌는 따로 굴러간다 — 환율이 있는 날만 원화로 더한 표시용 값이고 판단에 쓰지 않는다" />{/if}
    </p>
    {#if curve.flows.length}
      <ul class="flows">
        {#each curve.flows as f, i (f.flow_id ?? i)}
          <li><Term domain="flowKind" code={f.kind} /> <span class="tnum">{amountText(f.amount_krw, 'KRW')}</span> <span class="d">{f.from_date ? tradeDay(f.from_date) : '—'} → {f.to_date ? tradeDay(f.to_date) : '—'}</span></li>
        {/each}
      </ul>
    {/if}
  </div>
{/if}

<style>
  .curve {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 10px;
    min-width: 0;
  }

  .stats {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 28px;
    margin: 0;
  }

  .stats div {
    display: grid;
    gap: 2px;
  }

  .stats dt {
    display: flex;
    align-items: center;
    gap: 4px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .stats dd {
    margin: 0;
    font-size: var(--fs-15);
    color: var(--ink2);
  }

  .stats dd.strong {
    color: var(--ink);
    font-weight: 600;
  }

  .d {
    font-variant-numeric: tabular-nums;
    color: var(--ink3);
  }

  .dir-up {
    color: var(--up);
  }

  .dir-down {
    color: var(--down);
  }

  .foot {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 12px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .flows {
    display: grid;
    gap: 4px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .none {
    font-size: var(--fs-13);
    color: var(--ink3);
  }
</style>
