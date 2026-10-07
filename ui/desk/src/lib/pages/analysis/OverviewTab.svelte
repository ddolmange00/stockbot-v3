<script lang="ts">
  /**
   * 종합(기본 탭, §5.4 · 2026-09-27 재구성) — 결론 먼저, 근거는 펼쳐 보기.
   * 왼쪽: 종목 요약 = 지금 계획(`ui.symbol_plan.v1` — 기다리는 자리·조건·근거·손절·사다리, 서버 문장 그대로, 차트에 계획 선·자리 상자) 다음에
   * 종합 전망(§19.2 — 패턴 · 시나리오 · 관점 · 꿀종목 한 줄 결론 + AI 요약 + 근거) 다음에 지표 요약(추세 · 가격 위치 ·
   * 밸류에이션 · 수익성·안정성 · 성장 · 수급 · 레벨 · 일정 — 값마다 생산자 판정) → 차트(겹침 토글)
   * → 최근 공시(같은 제목 묶음 + 요지) → [근거 펼쳐 보기](지평 점수 · 슬리브 신호 · 사업 개요).
   * 오른쪽: 호가(실시간 1단계) · 지표 판정(섹터 · 자기 이력 대비) · 선정 품질(재무 구획의 생산자 판정) · 핵심 레벨 · 시나리오(러너 카드,
   * 없으면 [시나리오 보기] 요청) · 수급 N거래일(국장 — 수급 구획의 일별 행). 2026-10-07 대표님: 다른 탭에 들어가야 보이던 것을 첫 화면에.
   * 화면은 값·판정을 만들지 않는다 — 판정 = `metric_evaluations.v1`, 차트 값 = 서버 `overlays`, 시나리오 = 러너·분석용 계약.
   */
  import type { BotEnvelope, ChartEnvelope, ChartTf, FinancialsBody, FlowBody, OverviewBody } from '../../data/instrument';
  import type { LiveMessage } from '../../data/live';
  import type { FetchError } from '../../data/protocol';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Term from '../../widgets/Term.svelte';
  import Section from '../auto/Section.svelte';
  import ChartPanel from './ChartPanel.svelte';
  import DisclosureList from './DisclosureList.svelte';
  import FlowDays from './FlowDays.svelte';
  import ObservedTags from './ObservedTags.svelte';
  import OrderBookPanel from './OrderBookPanel.svelte';
  import SelectionQuality from './SelectionQuality.svelte';
  import MetricsPanel from './MetricsPanel.svelte';
  import OutlookPanel from './OutlookPanel.svelte';
  import PlanBlock from './PlanBlock.svelte';
  import { PlanTracker } from './plan.svelte';
  import { mergeLevels, planBoxes, planLevels, runnerZoneBox } from './planView';
  import ScenarioCard from './ScenarioCard.svelte';
  import ScenarioOnDemand from './ScenarioOnDemand.svelte';
  import SummaryPanel from './SummaryPanel.svelte';
  import SkFeed from '../../widgets/skeleton/SkFeed.svelte';
  import SkKeyValues from '../../widgets/skeleton/SkKeyValues.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import { field, levelsOf, numberText, priceText, slotOfLevel } from './view';

  let {
    market,
    symbol,
    body,
    chart,
    daily: dailyEnv,
    chartError,
    chartPending,
    chartSince = null,
    headPending = false,
    headSince = null,
    tf,
    ontf,
    bot,
    newsHref,
    flowHref,
    flow = null,
    financials = null,
    live = null,
    onchartretry,
  }: {
    market: 'KR' | 'US';
    symbol: string;
    body: OverviewBody | null;
    chart: ChartEnvelope | null;
    /** 요약·레벨이 읽는 일봉 응답(차트 칸이 분봉을 보여도 요약은 일봉 값). */
    daily: ChartEnvelope | null;
    chartError: FetchError | null;
    chartPending: boolean;
    chartSince?: number | null;
    /** 1단 분석(개요 조회)을 받는 중인가 · 보낸 시각 — 요약·공시·지표 자리의 진행 줄. */
    headPending?: boolean;
    headSince?: number | null;
    tf: ChartTf;
    ontf: (tf: ChartTf) => void;
    bot: BotEnvelope | null;
    newsHref: string;
    /** 수급·가격 탭 주소(수급 N거래일의 [일별 표]). */
    flowHref: string;
    /** 수급 구획 본문(국장만 받는다) — 투자자 일별 행. */
    flow?: FlowBody | null;
    /** 재무 구획 본문 — 선정 품질. */
    financials?: FinancialsBody | null;
    /** 이 종목의 실시간 값(다른 종목이면 null) — 호가. */
    live?: LiveMessage | null;
    onchartretry: () => void;
  } = $props();

  const SUMMARY_ROWS = ['추세', '가격 위치', '밸류에이션', '수익성 · 안정성', '성장', '수급', '핵심 레벨', '일정'];

  const b = $derived(bot?.data ?? null);
  const cards = $derived(b?.scenario_cards ?? []);
  const plan = new PlanTracker();
  $effect(() => {
    plan.set(market, symbol);
  });
  const planData = $derived(plan.data);
  const levels = $derived(mergeLevels(b ? levelsOf(cards, b.positions) : [], planLevels(planData?.chart.lines ?? [])));
  // 러너 지지 존(세대 17)이 먼저, 그다음 계획 자리(데스크 존 계산).
  const runnerZone = $derived(b?.structure_zone ?? null);
  const planZones = $derived([...runnerZoneBox(runnerZone, chart?.data.bars ?? []), ...planBoxes(planData, chart?.data.bars ?? [])]);
  const marks = $derived(body?.disclosure_marks.filter((m) => m.date !== null).map((m) => ({ id: m.id, date: m.date as string, label: m.title ?? m.id })) ?? []);
  let activeSlot = $state<string | null>(null);

  const daily = $derived(dailyEnv?.data.tf === 'D1' ? dailyEnv.data : null);
  const ov = $derived(daily?.overlays ?? null);
  const tech = $derived(body?.technicals.value ?? null);
  const candidateSource = $derived(field(body?.snapshot.value, 'candidate_source'));
  const inputCandidateId = $derived(field(candidateSource, 'candidate_id'));
  const inputCandidateCutoff = $derived(field(candidateSource, 'candidate_pit_cutoff'));
  const metricGap = $derived(body?.gaps.find((g) => g.field === 'metric_evaluations')?.reason ?? null);

  function openEvent(id: string) {
    overlays.open('modal', { type: 'instrumentEvent', market, symbol, id });
  }
</script>

<div class="ov">
  <div class="main">
    <Section id="summary" eyebrow="SUMMARY" title="종목 요약">
      <PlanBlock plan={planData} error={plan.error} pending={plan.pending} since={plan.since} onretry={() => plan.retry()} />
      <OutlookPanel {market} {symbol} />
      <h3 class="sub">지표 요약 <span class="dim">— 값과 판정(섹터·자기 이력 대비)</span></h3>
      {#if body}
        <SummaryPanel {market} {body} chart={daily} />
        {#if typeof inputCandidateId === 'string'}
          <p class="line">후보 입력 {inputCandidateId} · 후보 기준 시각 {typeof inputCandidateCutoff === 'string' ? kstStamp(inputCandidateCutoff, now.minute) : '시각 미확인'} · 이후 분석과 당시 선정 판단을 구분</p>
        {/if}
      {:else if headPending}
        <SkKeyValues labels={SUMMARY_ROWS} label="1단 분석" since={headSince} />
      {:else}
        <SummaryPanel {market} {body} chart={daily} />
      {/if}
    </Section>

    <Section id="chart" eyebrow="CHART" title="차트">
      <ChartPanel
        env={chart}
        error={chartError}
        pending={chartPending}
        since={chartSince}
        {levels}
        {planZones}
        {runnerZone}
        {marks}
        {tf}
        {ontf}
        height={400}
        onretry={onchartretry}
        onlevel={(key) => (activeSlot = slotOfLevel(key))}
        onmark={openEvent}
      />
    </Section>

    <Section id="filings" eyebrow="FILINGS" title="최근 공시" action={{ href: newsHref, label: body && body.disclosure_total > body.latest_disclosures.length ? `전체 ${body.disclosure_total}건 →` : '공시·뉴스 →' }}>
      {#if body}
        <DisclosureList items={body.latest_disclosures} {market} {symbol} />
      {:else if headPending}
        <SkFeed rows={3} label="공시" since={headSince} />
      {:else}
        <p class="dim">분석 없음</p>
      {/if}
    </Section>

    {#if body && (body.horizon_scores || body.sleeves || body.business_summary.text)}
      <details class="why">
        <summary>근거 펼쳐 보기 — 지평 점수 상세 · 슬리브 신호 · 사업 개요</summary>
        {#if body.horizon_scores}
          {@const hs = body.horizon_scores}
          <h3 class="sub">지평 점수 <span class="dim">— 연구용 사전 점수(주문 입력 아님) · 지평끼리 합산하지 않음{#if hs.analysis_basis} · {say('outlookBasis', hs.analysis_basis)}{/if}{#if hs.pit_cutoff} · 분석 기준 {kstStamp(hs.pit_cutoff, now.minute)}{/if}</span></h3>
          {#if hs.filing_risk_status === 'UNKNOWN'}<p class="line">공시 위험 판단 미확인 — 중요도만으로 위험을 확정하지 않음</p>{/if}
          {#if hs.daily_basis}
            {#if hs.analysis_reprocessing}
              <p class="line">과거 입력 보정 판본 · 당시 판단과 구분 · 부모 분석 {hs.analysis_reprocessing.parent_analysis_id} · 재처리 {hs.analysis_reprocessing.reprocessed_at}</p>
            {/if}
            <p class="line">분석 일봉 — {typeof hs.daily_basis.completed_through === 'string' ? `${hs.daily_basis.completed_through} 완료분까지` : '완료 기준 미확인'}{typeof hs.daily_basis.included_count === 'number' ? ` · ${hs.daily_basis.included_count}봉` : ''}{typeof hs.daily_basis.blank_reason === 'string' ? ` · ${hs.daily_basis.blank_reason}` : ''}</p>
            <p class="line">가격 관측 — {hs.price_receipt?.as_of ? kstStamp(hs.price_receipt.as_of, now.minute) : '관측 시각 없음'} · 가격과 완료 일봉의 기준을 각각 표시</p>
          {:else if Object.hasOwn(hs, 'daily_basis')}
            <p class="line">완료 일봉 기준 영수증 없음 — 원래 분석의 봉 기준 미확인</p>
          {/if}
          <dl class="read">
            {#each hs.scores as h (h.horizon)}
              <div>
                <dt><Term domain="scoreHorizon" code={h.horizon} /></dt>
                <dd class="tnum">
                  {#if h.score.score !== null}<b>{numberText(h.score.score)}</b>{#if h.score.grade} · {h.score.grade}{/if} ·{/if}
                  <Term domain="horizonStatus" code={h.score.status} />
                  {#if h.score.coverage !== null}<span class="dim"> · 근거 {Math.round(h.score.coverage * 100)}%</span>{/if}
                </dd>
              </div>
              {#if h.score.missing_evidence.length}
                <p class="line">빠진 근거 — {#each h.score.missing_evidence as m, i (m)}{i ? ' · ' : ''}<Term domain="researchCode" code={m} />{/each}</p>
              {/if}
            {/each}
          </dl>
        {/if}
        {#if body.sleeves}
          <h3 class="sub">슬리브 신호 · 반대 근거 <span class="dim">— 관찰 전용</span></h3>
          {#each body.sleeves as s, i (s.sleeve ?? i)}
            <div class="sleeve">
              <p><b><Term domain="researchSleeve" code={s.sleeve} /></b> · <Term domain="sleeveStatus" code={s.status} /></p>
              {#if s.observed_signals.length}<p class="line">신호 — {#each s.observed_signals as c, j (c)}{j ? ' · ' : ''}<Term domain="researchCode" code={c} />{/each}</p>{/if}
              {#if s.counter_evidence.length}<p class="line">반대 근거 — {#each s.counter_evidence as c, j (c)}{j ? ' · ' : ''}<Term domain="researchCode" code={c} />{/each}</p>{/if}
            </div>
          {/each}
        {/if}
        {#if body.business_summary.text}
          <h3 class="sub">사업 개요(원문)</h3>
          <p class="biz">{body.business_summary.text}</p>
        {/if}
      </details>
    {/if}
  </div>

  <aside class="side">
    <Section id="orderbook" eyebrow="ORDER BOOK" title="호가">
      <OrderBookPanel {live} />
    </Section>

    <Section id="metrics" eyebrow="METRICS" title="지표 판정">
      {#if body}
        <MetricsPanel evals={body.metric_evaluations} gap={metricGap} />
      {:else if headPending}
        <SkLines lines={8} since={headSince} />
      {:else}
        <p class="dim">분석 없음</p>
      {/if}
    </Section>

    {#if body}
      <ObservedTags block={body.observed_tags} />
    {/if}

    {#if financials?.selection_quality}
      <SelectionQuality block={financials.selection_quality} />
    {/if}

    <Section id="levels" eyebrow="LEVELS" title="핵심 레벨">
      {#if !daily && (chartPending || headPending)}
        <SkKeyValues labels={['저항', '지지', '52주 고가', '52주 저가', '거래 집중 가격']} since={chartSince ?? headSince} />
      {:else}
      <dl class="read">
        {#if ov?.swings}
          <div><dt>저항 · 가장 가까운 스윙 고점</dt><dd class="tnum" use:tip={ov.swings.resistance_blank_reason}>{priceText(ov.swings.resistance)}</dd></div>
          <div><dt>지지 · 가장 가까운 스윙 저점</dt><dd class="tnum" use:tip={ov.swings.support_blank_reason}>{priceText(ov.swings.support)}</dd></div>
        {/if}
        {#if ov?.range_52w && ov.range_52w.high !== null}
          <div><dt>252세션 고가</dt><dd class="tnum">{priceText(ov.range_52w.high)} <span class="dim">{ov.range_52w.high_date ?? ''}</span></dd></div>
          <div><dt>252세션 저가</dt><dd class="tnum">{priceText(ov.range_52w.low)} <span class="dim">{ov.range_52w.low_date ?? ''}</span></dd></div>
        {/if}
        {#if field(tech, 'vp_poc') !== null}
          <div><dt>거래 집중 가격</dt><dd class="tnum">{numberText(field(tech, 'vp_poc'))}</dd></div>
          <div><dt>가치 영역(거래 70%)</dt><dd class="tnum">{numberText(field(tech, 'vp_val'))} ~ {numberText(field(tech, 'vp_vah'))}</dd></div>
        {/if}
        {#if field(tech, 'supply_zone_lo') !== null}
          <div><dt>위 매물대</dt><dd class="tnum">{numberText(field(tech, 'supply_zone_lo'))} ~ {numberText(field(tech, 'supply_zone_hi'))}</dd></div>
        {/if}
        {#if field(tech, 'prior_high') !== null}
          <div><dt>전일 고가 · 저가</dt><dd class="tnum">{numberText(field(tech, 'prior_high'))} · {numberText(field(tech, 'prior_low'))}</dd></div>
        {/if}
        {#each levels as l (l.key)}
          <div><dt>러너 {l.label.split(' ').slice(0, -1).join(' ')}</dt><dd class="tnum">{priceText(l.price)}</dd></div>
        {/each}
      </dl>
      {#if !ov?.swings && field(tech, 'vp_poc') === null && !levels.length}<p class="dim">레벨 값 없음</p>{/if}
      {/if}
      <p class="dim">
        스윙·252세션 = lake 일봉{daily?.last_trade_date ? ` ${daily.last_trade_date}까지` : ''}{field(tech, 'vp_poc') !== null ? ' · 거래 집중·매물대 = 분석 정본 기술지표' : ''}
      </p>
    </Section>

    <Section id="scenario" eyebrow="SCENARIO" title="시나리오">
      {#if b && cards.length}
        {#each cards as card (card.slot)}
          <ScenarioCard {card} gaps={b.gaps} active={activeSlot === card.slot} />
        {/each}
        {#if b.scenario_cards_total_count > cards.length}<p class="dim">러너 시나리오 {b.scenario_cards_total_count}건 중 {cards.length}건 — 나머지는 시나리오 탭</p>{/if}
      {:else}
        {#if b}<p class="dim" use:tip={b.scenario_blank_reason}>러너 시나리오 없음{b.tracked === false ? ' — 러너 유니버스 밖' : ''}</p>{/if}
        <ScenarioOnDemand {market} {symbol} />
      {/if}
    </Section>

    {#if market === 'KR'}
      <Section id="flowdays" eyebrow="FLOW" title="투자자 수급">
        <FlowDays daily={flow?.investor_daily ?? null} blank={flow?.investor_blank_reason ?? null} href={flowHref} />
      </Section>
    {/if}
  </aside>

  {#if market === 'US'}
    <p class="absent">이 시장에 없는 항목: 투자자별 수급(외국인·기관·개인 — 미국은 공개 원천 없음)</p>
  {/if}
</div>

<style>
  .ov {
    display: grid;
    grid-template-columns: minmax(0, 8fr) minmax(0, 4fr);
    gap: var(--sp-24) var(--gutter);
    align-items: start;
  }

  .main,
  .side {
    display: grid;
    gap: var(--sp-24);
    min-width: 0;
  }

  .absent {
    grid-column: 1 / -1;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  @media (max-width: 1100px) {
    .ov {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  .why {
    border-top: 1px solid var(--line);
    padding-top: 12px;
  }

  .why > summary {
    cursor: pointer;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .dim,
  .line {
    font-size: var(--fs-12);
    color: var(--ink3);
    overflow-wrap: anywhere;
  }

  .sub {
    margin-top: 14px;
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink2);
  }

  .biz {
    font-size: var(--fs-14);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .read {
    display: grid;
    gap: 2px;
  }

  .read div {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    min-height: var(--kv-row-h);
    align-items: baseline;
    border-bottom: 1px solid var(--line);
  }

  dt {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  dd {
    font-size: var(--fs-14);
    color: var(--ink);
    text-align: right;
  }

  .sleeve {
    padding: 6px 0;
    border-bottom: 1px solid var(--line);
  }

  .sleeve p {
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }
</style>
