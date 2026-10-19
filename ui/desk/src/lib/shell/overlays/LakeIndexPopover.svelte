<script lang="ts">
  /**
   * 국장 지수 상세 팝오버(lake) — 시장판 VKOSPI 칸을 누르면(2026-09-24 대표님 "vkospi … 그냥 시장탭에 두면 되는거 아니야?").
   * 값은 ui.market_context.v1 그대로: 지금 값(장중 실시간 또는 거래일 종가, market_context.ts lakeIndexOf) · KIS 전일 대비율 · 서버
   * 나이·마감 판정 · 일별 종가 추이 + 직전 거래일 대비 · 창 안 백분위. 무엇을 재는지 한 줄만 싣고 해석 문장은 싣지 않는다.
   */
  import { errorText, reasonText } from '../../blank';
  import { desk } from '../../data/client.svelte';
  import { lakeIndexOf } from '../../data/market_context';
  import { kstDay, kstStamp, level, pct, signed, tradeDay } from '../../format';
  import { now } from '../../now.svelte';
  import Sparkline from '../../widgets/Sparkline.svelte';
  import StaleChip from '../../widgets/state/StaleChip.svelte';
  import Popover from '../Popover.svelte';
  import type { OverlayEntry } from '../overlay.svelte';
  import { tip } from '../tooltip.svelte';

  let { entry, name }: { entry: OverlayEntry; name: 'vkospi' } = $props();

  const SPEC = {
    vkospi: { title: 'VKOSPI', what: 'KOSPI200 옵션 가격에 담긴 앞으로 30일 예상 변동성(연율 %)' },
  } as const;

  const spec = $derived(SPEC[name]);
  const data = $derived(desk.marketContext.env?.data ?? null);
  const pick = $derived(data ? lakeIndexOf(data, name) : null);
  const series = $derived(data?.markets.KR.series[`kr_mkt_${name}`] ?? null);
  const fullDay = (iso: string) => kstDay(Date.parse(iso)).replaceAll('-', '.');
</script>

<Popover {entry} label="{spec.title} 상세" width={340}>
  {#if pick && pick.value.value !== null}
    {@const v = pick.value}
    <div class="head" class:dim={v.stale}>
      <span class="ttl">{spec.title}</span>
      <span class="score tnum">{level(pick.value.value)}</span>
      {#if pick.change && pick.change.value !== null}
        <span class="chg tnum" class:u={pick.change.value > 0} class:d={pick.change.value < 0}>{pct(pick.change.value)}</span>
      {/if}
      <span class="at tnum">
        {pick.basis === 'daily' ? `${tradeDay(kstDay(Date.parse(v.ts)))} 종가` : `${kstStamp(v.ts, now.ms)} ${v.market_closed ? '마감' : '기준'}`}
      </span>
      {#if v.stale}<StaleChip asOf={v.ts} asOfShown={false} />{/if}
    </div>
    <p class="what">{spec.what}</p>
    {#if series}
      <p class="stats tnum">
        <span class="sl">일별 종가</span>
        <span class:u={(series.change ?? 0) > 0} class:d={(series.change ?? 0) < 0}>
          직전 거래일 대비 {series.change === null ? '값 없음' : signed(series.change)}
        </span>
        <span use:tip={`서버 계산 — 창 ${series.window_points}거래일 중 마지막 값 이하 비율`}>
          {series.window_points}거래일 중 백분위 {series.percentile === null ? '값 없음' : series.percentile.toFixed(1)}
        </span>
      </p>
      <div class="spark"><Sparkline points={series.points} height={44} label="{spec.title} 추이 {series.window_points}거래일" /></div>
      {#if series.first_ts}
        <p class="span tnum">{fullDay(series.first_ts)} → {fullDay(series.points[series.points.length - 1][0])}</p>
      {/if}
    {/if}
  {:else}
    <p class="gone">
      {spec.title} 값 없음 — {data?.markets.KR.state.blank_reason ?? (data ? `수집 기록 없음 — ${data.markets.KR.state.error_code ? errorText(null, data.markets.KR.state.error_code) : reasonText(data.blank_reason)}` : '시장 맥락 조회 모델을 아직 받지 않음')}
    </p>
  {/if}
</Popover>

<style>
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 12px;
  }

  .ttl {
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink);
  }

  .score {
    font: 500 24px / 1 var(--f-mono);
    color: var(--ink);
  }

  .chg {
    font: 500 var(--fs-14) / 1.3 var(--f-mono);
  }

  .at,
  .what,
  .span,
  .sl,
  .gone {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .what {
    margin-top: 4px;
  }

  .stats {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 14px;
    margin-top: 10px;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .u {
    color: var(--up);
  }

  .d {
    color: var(--down);
  }

  .spark {
    margin-top: 8px;
  }

  .span {
    margin-top: 2px;
  }

  .dim {
    opacity: 0.55;
  }
</style>
