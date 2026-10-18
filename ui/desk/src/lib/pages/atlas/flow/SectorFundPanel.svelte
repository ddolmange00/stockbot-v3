<script lang="ts">
  /**
   * 섹터 상세의 펀드 · ETF 분기 포지셔닝 칸(plan/UI.md §26.5) — "이 섹터의 펀드 보유 비중이 분기마다 어떻게 변했고, 그 변화를 어느 종목이
   * 이끌었나". 원천 = `ui.nport_sector_flow.v1` 의 이 섹터(atlas 섹터 id — TECH …) 그대로: 비중 · 비중 변화 · 가격 뺀 순매수 · 보유 펀드 ·
   * 패널 · 이끈 종목은 서버 값, 막대 길이만 화면이 그 열 안에서 맞춘다(값 아님). 흐름 지도 상세와 브리핑 섹터 모달이 같은 가게를 나눠 읽는다.
   */
  import { fundPositioning } from '../../../data/fundPositioning.svelte';
  import type { SectorPoint } from '../../../data/nport';
  import { analysisPath } from '../../../nav';
  import { router } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import type { LineSeries } from '../../../components/lineChart';
  import LineChart from '../../../components/LineChart.svelte';
  import ContractGap from '../../../widgets/state/ContractGap.svelte';
  import ErrorState from '../../../widgets/state/ErrorState.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import { measuredWhy, missingWhy, ratioPctText, usdText } from '../../analysis/nportView';

  let { market, sectorId }: { market: 'KR' | 'US'; sectorId: string } = $props();

  $effect(() => {
    if (market === 'US') fundPositioning.need('US');
  });
  const slot = $derived(market === 'US' ? fundPositioning.slot('US') : null);
  const data = $derived(slot?.env?.data ?? null);
  const series = $derived(data?.sectors.find((s) => s.sector === sectorId) ?? null);
  const quarters = $derived(data?.quarters ?? []);
  /** 이끈 종목 = 가장 늦은 분기의 서버 `drivers`(|흐름| 큰 순). */
  const lastPoint = $derived<SectorPoint | null>(series ? (series.points.at(-1) ?? null) : null);
  const shareLine = $derived<LineSeries[]>(
    series && series.points.length > 1
      ? [{ id: 'share', label: '펀드 보유 중 이 섹터 비중', points: series.points.map((p) => ({ x: p.quarter, y: p.share.value === null ? null : p.share.value * 100 })), tone: 'ink' }]
      : [],
  );
  /** 막대 길이의 기준 — 이 섹터 흐름 중 가장 큰 절댓값(그림 맞춤일 뿐). */
  const flowMax = $derived(series ? Math.max(0, ...series.points.map((p) => Math.abs(p.flow_usd.value ?? 0))) : 0);

  const flowText = (v: number | null) => (v === null ? '—' : usdText({ raw: Math.round(v), scale: 0, n: 1 }));
  const signedPct = (v: number | null, unit: '%p' | '%') =>
    v === null ? '—' : `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v * 100).toFixed(2)}${unit}`;
</script>

<section class="sf" aria-label="펀드 · ETF 분기 포지셔닝">
  <h4>펀드 · ETF 분기 포지셔닝 <span class="dim">— N-PORT, 등록 펀드 · ETF 보고</span></h4>
  {#if market === 'KR'}
    <ContractGap field="국장 섹터 펀드 포지셔닝" reason="ETF 보유의 섹터 노출 · 투자자별 순매수 섹터 합 — 생산 전" compact />
  {:else if slot?.error && !data}
    <ErrorState error={slot.error} pending={slot.pending} onretry={() => fundPositioning.reload('US')} />
  {:else if !data}
    <SkLines lines={3} label="분기 펀드 포지셔닝" since={slot?.since ?? null} />
  {:else if data.missing}
    {@const w = missingWhy(data.missing)}
    <p class="dim" use:tip={w?.tip ?? null}>{w?.text ?? '분기 펀드 포지셔닝 없음'} · {data.lag}</p>
  {:else if !series}
    <p class="dim">이 섹터는 분기 펀드 포지셔닝 표에 없음 — 서버 표의 섹터는 분류표({data.taxonomy?.version ?? '판 없음'}) 기준.</p>
  {:else}
    <p class="dim">{data.lag}</p>
    {#if shareLine.length}
      <figure>
        <figcaption>펀드 보유 가치 중 이 섹터 비중 <span class="dim">— 분기마다(섹터가 정해진 보유만)</span></figcaption>
        <LineChart series={shareLine} height={110} yFormat={(v) => `${v.toFixed(2)}%`} label="분기별 섹터 비중" />
      </figure>
    {/if}
    <div class="tbl-wrap">
      <table class="tbl">
        <thead>
          <tr><th>분기</th><th class="num">비중</th><th class="num">비중 변화</th><th class="num" colspan="2">가격 뺀 순매수</th><th class="num">보유 펀드</th></tr>
        </thead>
        <tbody>
          {#each series.points as p, i (p.quarter)}
            {@const q = quarters[i]}
            {@const flowWhy = measuredWhy(p.flow_usd)}
            {@const chWhy = measuredWhy(p.share_change)}
            <tr>
              <td class="tnum">{p.quarter}{#if q?.in_progress}<span class="dim" use:tip={'보고 창이 아직 다 덮이지 않음 — 펀드 수가 더 늘어난다'}> · 들어오는 중</span>{/if}</td>
              <td class="num tnum">{ratioPctText(p.share)}</td>
              <td class="num tnum" class:up={(p.share_change.value ?? 0) > 0} class:down={(p.share_change.value ?? 0) < 0} use:tip={chWhy?.tip ?? null}>{chWhy ? '—' : signedPct(p.share_change.value, '%p')}</td>
              <td class="num tnum" class:up={(p.flow_usd.value ?? 0) > 0} class:down={(p.flow_usd.value ?? 0) < 0} use:tip={flowWhy ? `${flowWhy.text} · ${flowWhy.tip}` : `직전 분기 섹터 가치 대비 ${signedPct(p.flow_pct.value, '%')} · 패널 ${p.panel_funds.toLocaleString('ko-KR')}곳${p.unpriced ? ` · 값 못 매긴 위치 ${p.unpriced.toLocaleString('ko-KR')}` : ''}`}>{flowText(p.flow_usd.value)}</td>
              <td class="bar" aria-hidden="true">
                {#if p.flow_usd.value !== null && flowMax > 0}<i class:neg={p.flow_usd.value < 0} style:width="{(Math.abs(p.flow_usd.value) / flowMax) * 100}%"></i>{/if}
              </td>
              <td class="num tnum">{p.holders.toLocaleString('ko-KR')}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    {#if lastPoint && lastPoint.drivers.length}
      <h5>{lastPoint.quarter} 흐름을 이끈 종목 <span class="dim">— 서버가 고른 |흐름| 큰 순</span></h5>
      <ul class="drivers">
        {#each lastPoint.drivers as d (d.instrument_id)}
          <li>
            {#if d.ticker}<a href={router.href(analysisPath(market, d.ticker))}>{d.ticker}</a>{:else}<span class="mono" use:tip={d.ticker_blank_reason}>{d.instrument_id}</span>{/if}
            <span class="tnum" class:up={d.flow_usd > 0} class:down={d.flow_usd < 0}>{flowText(d.flow_usd)}</span>
            <span class="tnum dim">{d.shares_change > 0 ? '+' : d.shares_change < 0 ? '−' : ''}{Math.abs(d.shares_change).toLocaleString('en-US', { maximumFractionDigits: 0 })}주</span>
          </li>
        {/each}
      </ul>
    {/if}
  {/if}
</section>

<style>
  .sf {
    display: grid;
    gap: 6px;
    min-width: 0;
  }

  h4,
  h5 {
    margin: 0;
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink);
  }

  h5 {
    font-weight: 500;
  }

  p {
    margin: 0;
  }

  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
    font-weight: 400;
  }

  figure {
    display: grid;
    gap: 4px;
    margin: 0;
    min-width: 0;
  }

  figcaption {
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .tbl-wrap {
    overflow-x: auto;
    min-width: 0;
  }

  .tbl {
    border-collapse: collapse;
    font-size: var(--fs-12);
    width: 100%;
  }

  .tbl th,
  .tbl td {
    padding: 3px 8px 3px 0;
    border-bottom: 1px solid var(--line);
    text-align: left;
  }

  .tbl th {
    font-weight: 400;
    color: var(--ink3);
    white-space: nowrap;
  }

  .num {
    text-align: right;
  }

  .tnum {
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  .bar {
    width: 64px;
  }

  .bar i {
    display: block;
    height: 6px;
    border-radius: 1px;
    background: var(--up);
  }

  .bar i.neg {
    background: var(--down);
  }

  .drivers {
    display: grid;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--fs-12);
  }

  .drivers li {
    display: flex;
    gap: 10px;
    padding: 2px 0;
    border-bottom: 1px solid var(--line);
  }

  .mono {
    font-family: var(--f-mono);
  }
</style>
