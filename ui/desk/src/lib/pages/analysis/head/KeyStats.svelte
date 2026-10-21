<script lang="ts">
  /**
   * 핵심 수치 띠(2026-10-14 개편, 명세 문제 4 — 머리에 핵심 수치가 없었다) — 이름 줄 바로 아래 한 줄: 시총 · PER · PBR · 52주 위치 막대 ·
   * 거래량·거래대금 · 외국인·기관(국장, 마지막 정산일) · 다음 일정. 상자 없이 라벨(흐린 글) + 값(고정폭 숫자), 좁으면 줄을 바꾼다(말줄임 없음).
   * 값은 서버 값 그대로 — 판정·점수를 새로 만들지 않는다: 시총·PER·PBR = `metric_evaluations.v1`, 52주 = 일봉 겹침 `range_52w`,
   * 거래량 = 실시간 값(없으면 마지막 일봉), 투자자 = `flow.investor_daily` 마지막 행(없으면 `investor_latest` 수량), 일정 = `upcoming_earnings`.
   * 아래 둘째 줄 = 기간 변화율(일봉 겹침 `period_returns`, G5 — 1주 · 1달 · 3달 · 6달 · 연초 이후 · 1년, 완료 종가 기준). TradingView 종목 페이지의
   * 기간 수익률 띠를 빌렸다(값은 우리 서버 것).
   * 값이 없는 칸은 흐린 짧은 말 + 툴팁 사유(0·"—"로 채우지 않는다). 목표가는 싣지 않는다(가격 판단처럼 읽힌다 — 실적 절의 컨센서스).
   */
  import type { ChartData, FlowBody, OverviewBody, PeriodKey } from '../../../data/instrument';
  import { sharesText, type FlowIntradayData } from '../../../data/flowIntraday';
  import type { LiveQuote } from '../../../data/live';
  import { tip } from '../../../shell/tooltip.svelte';
  import { field, metricValueText, numberText, priceText } from '../view';

  let {
    market,
    body,
    daily,
    flow = null,
    live = null,
    intraday = null,
  }: {
    market: 'KR' | 'US';
    body: OverviewBody | null;
    /** 일봉 응답(`tf = D1`) — 52주 범위·마지막 봉. */
    daily: ChartData | null;
    /** 수급 본문(국장만 받는다) — 투자자 일별 금액. */
    flow?: FlowBody | null;
    live?: LiveQuote | null;
    /** 장중 수급(DESK-1018 C6 `ui.instrument_flow_intraday.v1`) — 요약 한 줄(서버 값 그대로). */
    intraday?: FlowIntradayData | null;
  } = $props();

  const evals = $derived(body?.metric_evaluations ?? null);
  const metric = (key: string) => evals?.metrics.find((m) => m.metric === key) ?? null;
  const gapOf = (f: string) => body?.gaps.find((g) => g.field === f)?.reason ?? null;
  const range = $derived(daily?.tf === 'D1' ? (daily.overlays?.range_52w ?? null) : null);
  const periods = $derived(daily?.tf === 'D1' ? (daily.overlays?.period_returns ?? null) : null);
  const PERIODS: { key: PeriodKey; label: string }[] = [
    { key: 'w1', label: '1주' },
    { key: 'm1', label: '1달' },
    { key: 'm3', label: '3달' },
    { key: 'm6', label: '6달' },
    { key: 'ytd', label: '연초 이후' },
    { key: 'y1', label: '1년' },
  ];
  const signedPctText = (v: number) => `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(2)}%`;
  const lastBar = $derived(daily?.tf === 'D1' ? (daily.bars?.at(-1) ?? null) : null);

  const volume = $derived.by(() => {
    if (live?.day_volume !== null && live?.day_volume !== undefined && live.session !== null) return { text: `${numberText(live.day_volume)}주`, note: '오늘 실시간 누적' };
    if (lastBar?.volume !== null && lastBar?.volume !== undefined) return { text: `${numberText(lastBar.volume)}주`, note: `${lastBar.date} 일봉` };
    return null;
  });
  const turnover = $derived(lastBar?.turnover ? { text: moneyShort(Number(lastBar.turnover)), note: `${lastBar.date} 일봉 거래대금` } : null);

  /** 투자자 — 마지막 정산일 금액(억원). 없으면 분석 정본의 마지막 수량. */
  const investors = $derived.by(() => {
    if (market !== 'KR') return null;
    const rows = (flow?.investor_daily?.rows ?? []).filter((r) => r.date).sort((a, b) => (a.date! < b.date! ? -1 : 1));
    const last = rows.at(-1) ?? null;
    if (last && flow?.investor_daily?.value_unit === 'KRW') {
      return { date: last.date, unit: '억', foreign: last.foreign_net_value, inst: last.institution_net_value, scale: 1e8 };
    }
    const iv = body?.investor_latest ?? null;
    if (iv) return { date: iv.date, unit: '주', foreign: iv.foreign_net_qty, inst: iv.institution_net_qty, scale: 1 };
    return null;
  });

  const earnings = $derived(body?.upcoming_earnings?.value ?? null);
  const nextDate = $derived(earnings && typeof field(earnings, 'event_date') === 'string' ? (field(earnings, 'event_date') as string) : null);

  function moneyShort(v: number): string {
    if (!Number.isFinite(v)) return '—';
    if (market === 'KR') {
      const a = Math.abs(v);
      if (a >= 1e12) return `${(v / 1e12).toLocaleString('ko-KR', { maximumFractionDigits: 1 })}조 원`;
      if (a >= 1e8) return `${Math.round(v / 1e8).toLocaleString('ko-KR')}억 원`;
      return `${Math.round(v).toLocaleString('ko-KR')}원`;
    }
    const a = Math.abs(v);
    if (a >= 1e9) return `$${(v / 1e9).toLocaleString('en-US', { maximumFractionDigits: 1 })}B`;
    if (a >= 1e6) return `$${(v / 1e6).toLocaleString('en-US', { maximumFractionDigits: 1 })}M`;
    return `$${Math.round(v).toLocaleString('en-US')}`;
  }

  function signed(v: number | null, scale: number, unit: string): string {
    if (v === null) return '—';
    const n = Math.round(v / scale);
    return `${n > 0 ? '+' : n < 0 ? '−' : ''}${Math.abs(n).toLocaleString('ko-KR')}${unit}`;
  }
</script>

{#snippet stat(key: string, label: string)}
  {@const m = metric(key)}
  <div class="st">
    <span class="k">{label}</span>
    {#if m && m.value !== null}
      <b class="tnum" use:tip={m.as_of ? `기준 ${m.as_of}${m.period ? ` · ${m.period}` : ''}` : null}>{metricValueText(m.value, m.unit)}</b>
    {:else}
      <span class="none" use:tip={m?.blank_reason ?? gapOf('metric_evaluations') ?? '판정 블록 없음'}>값 없음</span>
    {/if}
  </div>
{/snippet}

<div class="ks" aria-label="핵심 수치">
  {@render stat('market_cap', '시총')}
  {@render stat('per', 'PER')}
  {@render stat('pbr', 'PBR')}

  <div class="st">
    <span class="k">52주</span>
    {#if range && range.position_pct !== null && range.low !== null && range.high !== null}
      <b class="tnum">{priceText(range.low)}</b>
      <span class="r52" role="img" aria-label="52주 범위 안 {Math.round(range.position_pct)}% 지점" use:tip={`252세션 고 ${priceText(range.high)}(${range.high_date ?? '—'}) · 저 ${priceText(range.low)}(${range.low_date ?? '—'}) · 기준 종가 ${priceText(range.close)}`}>
        <i style:left="{Math.min(100, Math.max(0, range.position_pct))}%"></i>
      </span>
      <b class="tnum">{priceText(range.high)}</b>
      <span class="k tnum">{Math.round(range.position_pct)}%</span>
    {:else}
      <span class="none" use:tip={range?.blank_reason ?? daily?.overlays?.blank_reason ?? daily?.bars_blank_reason ?? null}>범위 없음</span>
    {/if}
  </div>

  <div class="st">
    <span class="k">거래량</span>
    {#if volume}<b class="tnum" use:tip={volume.note}>{volume.text}</b>{:else}<span class="none">값 없음</span>{/if}
  </div>
  {#if turnover}
    <div class="st">
      <span class="k">거래대금</span>
      <b class="tnum" use:tip={turnover.note}>{turnover.text}</b>
    </div>
  {/if}

  {#if market === 'KR'}
    {#if investors}
      <div class="st" use:tip={`${investors.date ?? '—'} 정산${investors.unit === '주' ? ' · 수량(금액은 수급 본문을 받으면)' : ''}`}>
        <span class="k">외국인</span>
        <b class="tnum" class:up={(investors.foreign ?? 0) > 0} class:down={(investors.foreign ?? 0) < 0}>{signed(investors.foreign, investors.scale, investors.unit)}</b>
        <span class="k">기관</span>
        <b class="tnum" class:up={(investors.inst ?? 0) > 0} class:down={(investors.inst ?? 0) < 0}>{signed(investors.inst, investors.scale, investors.unit)}</b>
      </div>
    {:else}
      <div class="st"><span class="k">투자자</span><span class="none" use:tip={flow?.investor_blank_reason ?? gapOf('investor_today')}>값 없음</span></div>
    {/if}
  {/if}

  {#if intraday}
    {@const sm = intraday.summary}
    <div class="st" use:tip={`장중 수급 — ${intraday.investor.date ?? intraday.strength.date ?? '세션 기록 없음'}${intraday.in_session ? ' · 정규장' : ' · 정규장 밖(마지막 세션 기록)'}`}>
      <span class="k">장중</span>
      {#if market === 'KR'}
        <span class="k">외국계</span><b class="tnum" class:up={(sm.foreign_member_net_qty ?? 0) > 0} class:down={(sm.foreign_member_net_qty ?? 0) < 0} use:tip={sm.reasons.foreign_member_net_qty}>{sharesText(sm.foreign_member_net_qty)}</b>
        <span class="k">프로그램</span><b class="tnum" class:up={(sm.program_net_qty ?? 0) > 0} class:down={(sm.program_net_qty ?? 0) < 0} use:tip={sm.reasons.program_net_qty}>{sharesText(sm.program_net_qty)}</b>
        <span class="k">체결강도</span><b class="tnum" use:tip={sm.reasons.cttr_last}>{sm.cttr_last ?? '—'}</b>
      {:else}
        <span class="k">매수 주도</span><b class="tnum" use:tip={sm.reasons.buy_ratio_session ?? '매수·매도 누적 체결량 증분(방향 미검증)'}>{sm.buy_ratio_session === null ? '—' : `${(Number(sm.buy_ratio_session) * 100).toFixed(1)}%`}</b>
      {/if}
      <span class="k">대량</span><b class="tnum" class:up={(sm.large_net ?? 0) > 0} class:down={(sm.large_net ?? 0) < 0} use:tip={sm.reasons.large_net}>{sm.large_net === null ? '—' : `${sm.large_buy ?? 0}−${sm.large_sell ?? 0}`}</b>
    </div>
  {/if}

  <div class="st">
    <span class="k">다음 일정</span>
    {#if nextDate}
      <b class="tnum">실적 {nextDate}</b>
    {:else}
      <span class="none" use:tip={body?.upcoming_earnings?.blank_reason ?? null}>예정된 실적 발표 정보 없음</span>
    {/if}
  </div>
</div>

{#if periods && !periods.blank_reason}
  <div class="pr" aria-label="기간 변화율{periods.as_of ? ` — ${periods.as_of} 종가 기준` : ''}">
    {#each PERIODS as p (p.key)}
      {@const v = periods[p.key]}
      <div class="st">
        <span class="k">{p.label}</span>
        {#if v !== null}
          <b class="tnum" class:up={v > 0} class:down={v < 0} use:tip={p.key === 'ytd' && periods.ytd_base_date ? `${periods.ytd_base_date} 종가 대비` : null}>{signedPctText(v)}</b>
        {:else}
          <span class="none" use:tip={periods.reasons[p.key]}>값 없음</span>
        {/if}
      </div>
    {/each}
  </div>
{/if}

<style>
  .pr {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 18px;
    padding: 6px 0 10px;
    border-bottom: 1px solid var(--line);
    min-width: 0;
  }

  .ks {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 6px 22px;
    padding: 10px 0 12px;
    border-bottom: 1px solid var(--line);
    min-width: 0;
  }

  .st {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 6px;
    min-width: 0;
  }

  .k {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  b {
    font-size: var(--fs-14);
    font-weight: 500;
    color: var(--ink);
  }

  .none {
    font-size: var(--fs-13);
    color: var(--ink3);
    text-decoration: underline dotted;
    text-underline-offset: 3px;
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
  }

  .r52 {
    position: relative;
    display: inline-block;
    width: 72px;
    height: 4px;
    margin: 0 2px;
    border-radius: 2px;
    background: var(--s3);
    align-self: center;
  }

  .r52 i {
    position: absolute;
    top: -3px;
    width: 2px;
    height: 10px;
    margin-left: -1px;
    background: var(--ink);
  }

  /* 폰: 판독 칸 사이를 좁혀 두세 줄 안에 — 라벨 12 · 값 13. */
  @media (max-width: 760px) {
    .pr {
      gap: 2px 12px;
      padding: 4px 0 8px;
    }

    .ks {
      gap: 4px 14px;
      padding: 8px 0 10px;
    }

    .k,
    .none {
      font-size: var(--fs-12);
    }

    b {
      font-size: var(--fs-13);
    }

    .r52 {
      width: 56px;
    }
  }
</style>
