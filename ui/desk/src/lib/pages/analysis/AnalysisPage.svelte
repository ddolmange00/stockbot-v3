<script lang="ts">
  /**
   * 종목분석(§5.4) — "이 종목은 어떤가, 봇은 어떻게 판단했나". 9탭, 국장·미장 같은 깊이(§8). 원천 = §19 조회 모델:
   * 분석 정본(`ui.instrument_overview.v1`, 탭별 요청) · lake 완료 일봉(`ui.instrument_chart.v1`) · 러너 사실(`ui.runtime_instrument.v1`).
   * 시장은 주소(= 검색 결과의 analysis_market)가 정하고 UI 는 추정하지 않는다. 종목 이름은 종목 사전(Worker) → 서버 사전 조인 → 분석 정본 순.
   * 화면은 값을 만들지 않는다: 없는 값은 서버 사유·공백 줄. 쓰기 단추(관심 추가 · 시나리오 평가 요청)는 §22 운영 명령 어휘에 없어 비활성.
   */
  import { untrack } from 'svelte';
  import type { DictionaryEntry } from '../../data/contracts';
  import { desk, lookupSymbol, type LookupResult } from '../../data/client.svelte';
  import { isMarket, type InstrumentSection, type InstrumentRequest } from '../../data/instrument';
  import { currentError, describeError } from '../../data/protocol';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { analysisPath } from '../../nav';
  import { now } from '../../now.svelte';
  import { router } from '../../router.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { recent } from '../../shell/recent.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Term from '../../widgets/Term.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import StaleChip from '../../widgets/state/StaleChip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import PageFrame from '../PageFrame.svelte';
  import BlocksTab from './BlocksTab.svelte';
  import InvestorFlowPanel from './InvestorFlowPanel.svelte';
  import ChartTab from './ChartTab.svelte';
  import EvidenceTab from './EvidenceTab.svelte';
  import FinancialsTab from './FinancialsTab.svelte';
  import NewsTab from './NewsTab.svelte';
  import OverviewTab from './OverviewTab.svelte';
  import { InstrumentQuery } from './query.svelte';
  import RelationsTab from './RelationsTab.svelte';
  import ScenariosTab from './ScenariosTab.svelte';
  import { field, numberText } from './view';

  let { tab, market, symbol }: { tab: string; market: string | null; symbol: string | null } = $props();

  /** 러너가 게시를 바꾸는 박자 — 페이지가 열려 있는 동안 러너 사실을 이만큼마다 다시 확인한다(ETag 로 대부분 304). */
  const BOT_REFRESH_MS = 15_000;
  const TAB_SECTION: Record<string, InstrumentSection | null> = {
    overview: null,
    chart: null,
    scenarios: null,
    financials: 'financials',
    news: 'news',
    flow: 'flow',
    consensus: 'consensus',
    relations: 'relations',
    evidence: 'evidence',
  };

  const valid = $derived(isMarket(market) && !!symbol);
  const mkt = $derived(isMarket(market) ? market : null);

  const head = new InstrumentQuery<Extract<InstrumentRequest, { kind: 'overview' }>>();
  const section = new InstrumentQuery<Extract<InstrumentRequest, { kind: 'overview' }>>();
  const chart = new InstrumentQuery<Extract<InstrumentRequest, { kind: 'chart' }>>();
  const bot = new InstrumentQuery<Extract<InstrumentRequest, { kind: 'bot' }>>();

  const headReq = $derived(mkt && symbol ? { kind: 'overview' as const, market: mkt, symbol, section: 'overview' as const } : null);
  const sectionReq = $derived(mkt && symbol && TAB_SECTION[tab] ? { kind: 'overview' as const, market: mkt, symbol, section: TAB_SECTION[tab] as InstrumentSection } : null);
  const chartReq = $derived(mkt && symbol && (tab === 'overview' || tab === 'chart') ? { kind: 'chart' as const, market: mkt, symbol } : null);
  const botReq = $derived(mkt && symbol ? { kind: 'bot' as const, market: mkt, symbol } : null);

  $effect(() => head.set(headReq));
  $effect(() => section.set(sectionReq));
  $effect(() => chart.set(chartReq));
  $effect(() => bot.set(botReq));
  $effect(() => {
    const req = botReq;
    if (!req) return;
    const timer = setInterval(() => {
      if (document.visibilityState === 'visible') bot.reload(req);
    }, BOT_REFRESH_MS);
    return () => clearInterval(timer);
  });

  // 일봉 색인이 데워지는 중이면(PARTIAL·NOT_READY, §19) 잠시 뒤 다시 묻는다 — 서버가 뒤에서 데우고 있다(20번까지).
  const CHART_RETRY_MS = 1_500;
  let chartRetries = 0;
  $effect(() => {
    const req = chartReq;
    const completeness = chart.state.env?.data.completeness ?? null;
    if (!req || completeness === null || completeness === 'COMPLETE' || chartRetries >= 20) return;
    const timer = setTimeout(() => {
      chartRetries += 1;
      chart.reload(req);
    }, CHART_RETRY_MS);
    return () => clearTimeout(timer);
  });

  // ── 종목 사전(이름이 먼저 보이게 — 조회 모델보다 빨리 온다) ──
  function altName(r: DictionaryEntry): string | null {
    return r.name_ko ?? (r.name_en !== null && r.name_en !== r.name ? r.name_en : null);
  }
  const dictId = $derived(desk.dictionary.env?.snapshot_id ?? null);
  let lookup = $state<LookupResult | 'pending'>('pending');
  let lookedUp = '';
  $effect(() => {
    const m = market;
    const s = symbol;
    void dictId;
    if (!m || !s) return;
    let live = true;
    const key = `${m}/${s}`;
    if (key !== lookedUp) lookup = 'pending';
    lookedUp = key;
    lookupSymbol(m, s).then((found) => {
      if (live) lookup = found;
    });
    return () => {
      live = false;
    };
  });
  const ref = $derived(lookup === 'pending' ? 'pending' : lookup.ref);
  const dictFailure = $derived.by(() => {
    if (lookup === 'pending' || lookup.dictionary === 'ready') return null;
    const error = currentError(desk.dictionary);
    return error ? `사전 조회 실패 — ${describeError(error)}` : '사전 조회 실패 — 사전을 아직 받지 못함';
  });

  const headData = $derived(head.state.env?.data ?? null);
  const identity = $derived(headData?.identity ?? null);
  const overviewBody = $derived(headData?.content?.section === 'overview' ? headData.content.body : null);
  const snap = $derived(overviewBody?.snapshot ?? null);
  const displayName = $derived(
    (ref !== 'pending' && ref?.name) || headData?.name || (typeof field(identity, 'name') === 'string' ? (field(identity, 'name') as string) : null),
  );
  const botData = $derived(bot.state.env?.data ?? null);
  const firstCard = $derived(botData?.scenario_cards[0] ?? null);

  // 연 종목을 최근 목록에 남긴다(사전에서 찾은 종목만 — 이름을 지어내지 않는다).
  $effect(() => {
    const found = ref;
    if (found && found !== 'pending' && found.analysis_market) {
      const entry = { ...found, analysis_market: found.analysis_market };
      untrack(() => recent.addSymbol(entry));
    }
  });

  const recentSymbols = $derived(recent.symbols());

  function tabHref(t: string): string | null {
    return market && symbol ? analysisPath(market, symbol, t) : null;
  }

  function openSector(e: Event) {
    if (mkt && typeof field(identity, 'sector') === 'string') {
      overlays.open('modal', { type: 'sector', market: mkt, sector: field(identity, 'sector') as string }, { returnFocus: e.currentTarget as HTMLElement });
    }
  }

  const COMMAND_OFF = '쓰기 경로 없음 — §22 운영 명령 어휘는 제동·해제뿐(관심 추가·평가 요청 명령 없음)';
</script>

<PageFrame page="analysis" {tab} {tabHref}>
  {#snippet lead()}
    {#if market && symbol}
      <div class="sym" aria-label="선택한 종목">
        <p class="name-line">
          {#if displayName}
            <span class="name">{displayName}</span>
          {:else if ref === 'pending' && head.state.pending}
            <Skeleton width="180px" height="26px" />
          {:else}
            <span class="name missing">{symbol}</span>
          {/if}
          <button type="button" class="cmd" disabled use:tip={COMMAND_OFF} aria-label="관심 추가(비활성)">♥</button>
          <button type="button" class="cmd" disabled use:tip={COMMAND_OFF}>시나리오 평가 요청</button>
        </p>
        <p class="id-line">
          <span class="code mono">{symbol}</span>
          <span class="mkt mono">{market}</span>
          {#if field(identity, 'corp_class')}<span class="exch"><Term domain="exchange" code={field(identity, 'corp_class') as string} /></span>{/if}
          {#if ref !== 'pending' && ref && altName(ref)}<span class="alt">{altName(ref)}</span>{/if}
          {#if typeof field(identity, 'sector') === 'string'}
            <button type="button" class="chip" onclick={openSector}>{field(identity, 'sector')}</button>
          {/if}
          {#if typeof field(identity, 'industry') === 'string'}<span class="alt">{field(identity, 'industry')}</span>{/if}
          {#if ref === null && !displayName}<span class="note">{dictFailure ?? '종목 사전에 없음'}</span>{/if}
        </p>
        <p class="px-line">
          {#if snap && field(snap.value, 'price') !== null}
            <span class="px tnum">{numberText(field(snap.value, 'price'))}</span>
            {#if field(snap.value, 'price_currency')}<span class="dim">{field(snap.value, 'price_currency')}</span>{/if}
            <span class="dim">분석 기준가</span>
            {#if field(snap.value, 'price_session')}<span class="dim"><Term domain="priceSession" code={field(snap.value, 'price_session') as string} /></span>{/if}
            {#if snap.health === 'STALE'}<StaleChip asOf={snap.as_of} />{:else if typeof field(snap.value, 'price_as_of') === 'string'}<span class="dim tnum">as-of {kstStamp(field(snap.value, 'price_as_of') as string, now.minute)}</span>{/if}
            <span class="gap" use:tip={'실시간 시세 조회 모델 없음 — 분석 정본의 기준가만'}>등락 — 생산자 없음</span>
          {:else if headData && !headData.content}
            <span class="dim">{headData.blank_reason ?? '분석 정본 없음'}</span>
          {/if}
        </p>
        <p class="bot-line" aria-label="봇 좌표">
          {#if botData}
            {#if botData.tracked === false}
              <span class="coord dim" use:tip={botData.tracked_blank_reason}>러너 유니버스 밖</span>
            {:else if botData.runtime_source.status !== 'READY'}
              <span class="coord warn" use:tip={botData.runtime_source.blank_reason}>러너 {say('runtimeSource', botData.runtime_source.status, botData.runtime_source.status)}</span>
            {/if}
            <span class="coord">
              시나리오
              {#if firstCard}
                {firstCard.slot} · <Term domain="candidateState" code={firstCard.candidate.state} />{#if firstCard.candidate.entry_state} · <Term domain="entryState" code={firstCard.candidate.entry_state} />{/if}
                {#if botData.scenario_cards_total_count > 1}<span class="dim"> 외 {botData.scenario_cards_total_count - 1}</span>{/if}
              {:else}
                <span class="dim" use:tip={botData.scenario_blank_reason}>없음</span>
              {/if}
            </span>
            <span class="coord">Shadow 보유 {botData.positions.length ? `${botData.positions.length}건` : '없음'}</span>
            <span class="coord dim" use:tip={'러너 후보는 등급을 게시하지 않음(스캔 후보 등급은 시장 후보 페이지)'}>후보 등급 — 러너 어휘에 없음</span>
          {:else if bot.state.error}
            <span class="coord warn">러너 사실 — {describeError(bot.state.error)}</span>
          {:else}
            <Skeleton width="260px" height="16px" />
          {/if}
        </p>
      </div>
    {/if}
  {/snippet}

  {#if market && symbol && !valid}
    <Blank reason="시장 {market} — 종목분석은 국장(KR)·미장(US)만(주소의 시장 값이 러너 어휘가 아님)" />
  {:else if mkt && symbol}
    {@const hs = head.state}
    {#if tab === 'overview'}
      {#if hs.error && !hs.env}<ErrorState error={hs.error} pending={hs.pending} onretry={() => headReq && head.reload(headReq)} />{/if}
      {#if headData && !headData.content}<Blank reason={headData.blank_reason} />{/if}
      <OverviewTab
        market={mkt}
        {symbol}
        body={overviewBody}
        {identity}
        chart={chart.state.env}
        chartError={chart.state.error}
        chartPending={chart.state.pending}
        bot={bot.state.env}
        evidenceHref={analysisPath(mkt, symbol, 'evidence')}
        onchartretry={() => chartReq && chart.reload(chartReq)}
      />
    {:else if tab === 'chart'}
      <ChartTab
        market={mkt}
        {symbol}
        body={overviewBody}
        chart={chart.state.env}
        chartError={chart.state.error}
        chartPending={chart.state.pending}
        bot={bot.state.env}
        onchartretry={() => chartReq && chart.reload(chartReq)}
      />
    {:else if tab === 'scenarios'}
      <ScenariosTab bot={bot.state.env} error={bot.state.error} pending={bot.state.pending} onretry={() => botReq && bot.reload(botReq)} />
    {:else}
      {@const s = section.state}
      {@const content = s.env?.data.content ?? null}
      {#if s.error}<ErrorState error={s.error} pending={s.pending} onretry={() => sectionReq && section.reload(sectionReq)} compact={!!s.env} />{/if}
      {#if s.env && !content}
        <Blank reason={s.env.data.blank_reason} />
      {:else if content?.section === 'financials'}
        <FinancialsTab body={content.body} />
      {:else if content?.section === 'news'}
        <NewsTab body={content.body} market={mkt} {symbol} />
      {:else if content?.section === 'flow'}
        <InvestorFlowPanel body={content.body} />
        <BlocksTab
          blocks={[
            { key: 'investor_flow', title: '투자자별 흐름', block: content.body.investor_flow },
            { key: 'supply_snapshot', title: '투자자 순매수', block: content.body.supply_snapshot },
            { key: 'short_interest', title: '공매도 잔고', block: content.body.short_interest },
            { key: 'short_flow', title: '공매도·대차 흐름', block: content.body.short_flow },
            { key: 'credit_balance', title: '신용잔고', block: content.body.credit_balance },
            { key: 'institutional_ownership', title: '기관 보유', block: content.body.institutional_ownership },
            { key: 'governance', title: '지배구조·자본거래(내부자·주요 주주·자사주·희석)', block: content.body.governance },
          ]}
        />
      {:else if content?.section === 'consensus'}
        <BlocksTab
          blocks={[
            { key: 'consensus', title: '의견 분포·목표가', block: content.body.consensus },
            { key: 'upcoming_earnings', title: '실적 발표 일정', block: content.body.upcoming_earnings },
            { key: 'us_research', title: '미국 리서치', block: content.body.us_research },
          ]}
        />
      {:else if content?.section === 'relations'}
        <RelationsTab body={content.body} market={mkt} {symbol} />
      {:else if content?.section === 'evidence'}
        <EvidenceTab body={content.body} meta={s.env?.data.analysis ?? null} />
      {:else if !s.error}
        <SkLines lines={10} />
      {/if}
      {#if s.env?.data.defects.length}
        <p class="note">화면 가드가 뺀 행 {s.env.data.defects.length}건 — {s.env.data.defects.map((d) => d.reason).join(' · ')}</p>
      {/if}
    {/if}
  {:else}
    <div class="choose">
      <p class="lead-q">어느 종목을 볼까요? 시장은 종목 데이터가 정합니다.</p>
      <button type="button" class="open" onclick={() => overlays.open('modal', { type: 'palette' })}>
        종목 검색 열기 <kbd>/</kbd>
      </button>
      {#if recentSymbols.length}
        <div class="recent">
          <h2>최근 본 종목</h2>
          <ul>
            {#each recentSymbols as r (r.analysis_market + r.code)}
              <li>
                <a href={router.href(analysisPath(r.analysis_market, r.code))}>
                  <span class="r-name">{r.name ?? r.code}</span>
                  <span class="mono r-code">{r.code}</span>
                  <span class="mono r-mkt">{r.analysis_market}</span>
                </a>
              </li>
            {/each}
          </ul>
        </div>
      {/if}
    </div>
  {/if}
</PageFrame>

<style>
  .sym {
    display: grid;
    gap: 4px;
    min-width: 0;
  }

  .name-line {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px 12px;
    min-height: 26px;
    min-width: 0;
  }

  .id-line,
  .px-line,
  .bot-line {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 12px;
    min-height: 22px;
  }

  .name {
    font-size: var(--fs-20);
    line-height: 26px;
    font-weight: 600;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .name.missing {
    color: var(--ink2);
  }

  .cmd {
    padding: 1px 8px;
    border: 1px dashed var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-12);
    color: var(--ink3);
    cursor: not-allowed;
  }

  .code,
  .mkt {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .mkt {
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    padding: 1px 6px;
  }

  .exch,
  .alt {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .chip {
    padding: 1px 6px;
    border: 1px solid var(--line2);
    border-radius: var(--r-chip);
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .chip:hover {
    border-color: var(--ink3);
  }

  .px {
    font-size: var(--fs-18);
    font-weight: 600;
    color: var(--ink);
  }

  .dim,
  .gap {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .coord {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .warn {
    color: var(--warn);
  }

  .note {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .choose {
    display: grid;
    justify-items: start;
    gap: var(--sp-16);
    max-width: 72ch;
  }

  .lead-q {
    font-size: var(--fs-18);
    color: var(--ink);
  }

  .open {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    padding: 8px 12px;
    border: 1px solid var(--line2);
    border-radius: var(--r-panel);
    background: var(--s1);
    color: var(--ink);
    transition: background var(--dur-hover) var(--ease);
  }

  .open:hover {
    background: var(--s2);
  }

  .recent {
    display: grid;
    gap: var(--sp-8);
    width: 100%;
  }

  h2 {
    font-size: var(--fs-14);
    font-weight: 500;
    color: var(--ink3);
  }

  .recent ul {
    display: grid;
    border-top: 1px solid var(--line);
  }

  .recent a {
    display: flex;
    align-items: baseline;
    gap: 12px;
    min-height: var(--row-h);
    padding: 8px 4px;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-14);
  }

  .recent a:hover {
    background: var(--s1);
  }

  .r-name {
    color: var(--ink);
    font-weight: 500;
  }

  .r-code,
  .r-mkt {
    color: var(--ink3);
    font-size: var(--fs-13);
  }
</style>
