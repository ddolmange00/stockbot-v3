<script lang="ts">
  /**
   * 공포·탐욕 상세 팝오버 — 시장판 게이지를 누른 마우스 옆(2026-09-24 대표님 "저 차트랑 구성 7지표는 공탐 위젯 눌렀을때 마우스
   * 옆에 뜨게", "국장도 공탐지수 위젯 누르면 미장처럼 상세 뜨게 해"). 값은 ui.market_context.v1 그대로(나이·마감·변화·백분위 =
   * 서버 판정).
   * - 미장 = CNN Fear & Greed: 지수 · CNN 시각 · 추이 · 구성 7지표(CNN 방법론의 이름).
   * - 국장 = KOSPI 공포·탐욕(서버 산출 `stockbot_io.derive.kr_fear_greed` — 장중 수집마다 실시간 지수, 거래일마다 일별): 지수 ·
   *   산출 지표 수 · 일별 추이 · 지표 7개 중 산출 5개. 풋/콜 · 정크본드는 원자료가 없어 "산출 안 함"(0 이나 50 으로 채우지 않는다).
   * 지표 이름과 무엇을 재는지만 싣고 해석 문장은 싣지 않는다.
   */
  import { desk } from '../../data/client.svelte';
  import { fearGreedOf, fearGreedPart, type FearGreedPick } from '../../data/market_context';
  import { kstDay, kstStamp, signed, tradeDay } from '../../format';
  import { now } from '../../now.svelte';
  import Sparkline from '../../widgets/Sparkline.svelte';
  import StaleChip from '../../widgets/state/StaleChip.svelte';
  import Popover from '../Popover.svelte';
  import type { OverlayEntry } from '../overlay.svelte';
  import { tip } from '../tooltip.svelte';

  let { entry, market }: { entry: OverlayEntry; market: 'KR' | 'US' } = $props();

  /** [feature id 꼬리, 이름, 무엇을 재는지] — 산출하지 않는 지표는 셋째 칸이 산출하지 않는 사유. */
  type Component = readonly [key: string, name: string, what: string, computed: boolean];

  interface Spec {
    title: string;
    series: string;
    /** 시계열 한 점의 단위(국장 = 거래일 종가, 미장 = CNN 점). */
    unit: string;
    components: readonly Component[];
  }

  const SPECS: Readonly<Record<'KR' | 'US', Spec>> = {
    US: {
      title: 'CNN 공포·탐욕',
      series: 'us_mkt_fear_greed_cnn',
      unit: '개',
      components: [
        ['momentum', '모멘텀', 'S&P 500 과 125일 평균의 거리', true],
        ['strength', '주가 강도', '52주 신고가·신저가 종목 수', true],
        ['breadth', '시장 폭', '상승·하락 종목 거래량', true],
        ['put_call', '풋/콜', '풋·콜 옵션 거래 비율', true],
        ['volatility', '변동성', 'VIX 와 50일 평균', true],
        ['junk_bond', '정크본드 수요', '투자등급·정크본드 금리차', true],
        ['safe_haven', '안전자산 수요', '주식·채권 20일 수익률 차', true],
      ],
    },
    KR: {
      title: 'KOSPI 공포·탐욕',
      series: 'kr_mkt_fear_greed_kospi_daily',
      unit: '거래일',
      components: [
        ['momentum', '모멘텀', 'KOSPI ÷ 125거래일 평균 — 지난 250거래일 안 순위', true],
        ['strength', '주가 강도', 'KOSPI 의 250거래일 종가 범위 안 위치(종목별 52주 신고가·신저가 수 대신)', true],
        ['breadth', '시장 폭', 'KOSPI 상승·하락 종목 수 차 ÷ 합(당일)', true],
        ['put_call', '풋/콜', 'KOSPI200 옵션 풋·콜 거래량 원자료 미수집 — 산출 안 함', false],
        ['volatility', '변동성', 'VKOSPI ÷ 50거래일 평균 — 지난 250거래일 안 순위(높을수록 공포)', true],
        ['junk_bond', '정크본드 수요', '회사채·국고채 금리차 원자료 미수집 — 산출 안 함', false],
        ['safe_haven', '안전자산 수요', 'KOSPI 와 국고채10년 ETF 의 20거래일 수익률 차 — 지난 250거래일 안 순위', true],
      ],
    },
  };

  const spec = $derived(SPECS[market]);
  const data = $derived(desk.marketContext.env?.data ?? null);
  const block = $derived(data?.markets[market] ?? null);
  /** 게이지와 같은 값(market_context.ts fearGreedOf) — 국장은 실시간 또는 더 늦은 거래일 종가. */
  const pick = $derived(data ? fearGreedOf(data, market) : null);
  const index = $derived(pick?.value ?? null);
  const series = $derived(block?.series[spec.series] ?? null);

  /** 일별 점의 날짜(연도까지 — 1년 창의 양 끝이 헷갈리지 않게). 점 시각은 날짜 라벨이라 시각은 싣지 않는다. */
  const fullDay = (iso: string) => kstDay(Date.parse(iso)).replaceAll('-', '.');

  /** 지수 시각 한 줄 — 일별 종가 · 실시간 · 장 마감(서버 판정). 지연은 옆 표지가 말한다. */
  function when(p: FearGreedPick): string {
    if (p.basis === 'daily') return `${tradeDay(kstDay(Date.parse(p.value.ts)))} 종가 기준`;
    const at = kstStamp(p.value.ts, now.ms);
    return p.value.market_closed ? `${at} 마감` : `${at} 기준`;
  }
</script>

<Popover {entry} label="{spec.title} 상세" width={380}>
  {#if pick && index && index.value !== null}
    <div class="head" class:dim={index.stale}>
      <span class="ttl">{spec.title}</span>
      <span class="score tnum">{index.value.toFixed(1)}</span>
      <span class="at tnum">{when(pick)}</span>
      {#if index.stale}<StaleChip asOf={index.ts} asOfShown={false} />{/if}
    </div>
    {#if market === 'KR' && index.sample_n !== null}
      <p class="basis">산출 지표 {index.sample_n}개 평균</p>
    {/if}
    {#if series}
      <p class="stats tnum">
        {#if market === 'KR'}<span class="sl">일별 종가</span>{/if}
        <span class:u={(series.change ?? 0) > 0} class:d={(series.change ?? 0) < 0}>
          {market === 'KR' ? '직전 거래일 대비' : '직전 대비'} {series.change === null ? '—' : signed(series.change)}
        </span>
        <span use:tip={`서버 계산 — 창 ${series.window_points}${spec.unit} 중 마지막 값 이하 비율`}>
          {series.window_points}{spec.unit} 중 백분위 {series.percentile === null ? '—' : series.percentile.toFixed(1)}
        </span>
      </p>
      <div class="spark"><Sparkline points={series.points} height={44} label="{spec.title} 추이 {series.window_points}{spec.unit}" /></div>
      {#if series.first_ts}
        <p class="span tnum">{fullDay(series.first_ts)} → {fullDay(series.points[series.points.length - 1][0])}</p>
      {/if}
    {/if}
    <p class="sec">구성 7지표 <span class="scale">0 공포 · 100 탐욕</span></p>
    <ul class="comp">
      {#each spec.components as [key, name, what, computed] (key)}
        {@const c = computed && data ? fearGreedPart(data, market, pick, key) : null}
        <li class:dim={c?.stale ?? false} class:off={!computed}>
          <span class="cn" use:tip={what}>{name}</span>
          {#if computed}
            <span class="cbar" aria-hidden="true"><span style:width="{c && c.value !== null ? c.value : 0}%"></span></span>
            <span class="cv tnum">{c && c.value !== null ? c.value.toFixed(1) : '—'}</span>
          {:else}
            <span class="cx" use:tip={what}>산출 안 함</span>
          {/if}
        </li>
      {/each}
    </ul>
  {:else}
    <p class="gone">
      {spec.title} 값 없음 — {index
        ? '산출 지표가 모자라 이번 산출에 값이 없다'
        : (block?.state.blank_reason ?? (desk.marketContext.env ? '수집 기록 없음 — 사유 미제공' : '시장 맥락 조회 모델을 아직 받지 않음'))}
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

  .at,
  .span,
  .scale,
  .gone,
  .basis,
  .sl,
  .cx {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .basis {
    margin-top: 4px;
  }

  .stats {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 14px;
    margin-top: 8px;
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

  .sec {
    margin-top: 14px;
    padding-top: 10px;
    border-top: 1px solid var(--line);
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink);
  }

  .scale {
    margin-left: 8px;
    font-weight: 400;
  }

  .comp {
    display: grid;
    gap: 6px;
    margin-top: 8px;
  }

  .comp li {
    display: grid;
    grid-template-columns: 92px minmax(60px, 1fr) 40px;
    gap: 10px;
    align-items: center;
  }

  .comp li.off {
    grid-template-columns: 92px minmax(0, 1fr);
  }

  .cn {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .off .cn {
    color: var(--ink3);
  }

  .cbar {
    height: 6px;
    border-radius: 2px;
    background: var(--s2);
    overflow: hidden;
  }

  .cbar span {
    display: block;
    height: 100%;
    background: var(--ink2);
  }

  .cv {
    text-align: right;
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .dim {
    opacity: 0.55;
  }
</style>
