<script lang="ts">
  /**
   * 종목분석(§5.4) — "이 종목은 어떤가, 봇은 어떻게 판단했나". 9탭, 국장·미장 같은 깊이(§8). 원천 = §19 조회 모델:
   * 분석 정본(`ui.instrument_overview.v1`, 탭별 요청) · lake 완료 일봉(`ui.instrument_chart.v1`) · 러너 사실(`ui.runtime_instrument.v1`).
   * 시장은 주소(= 검색 결과의 analysis_market)가 정하고 UI 는 추정하지 않는다. 종목 이름은 종목 사전(Worker) → 서버 사전 조인 → 분석 정본 순.
   * 화면은 값을 만들지 않는다: 없는 값은 서버 사유·공백 줄. 머리 = 이름 · 코드 · 거래소 · 섹터 · 마지막 일봉 종가와 등락(서버 차트 값) ·
   * 러너 좌표 한 줄. 차트 시간틀(일봉 · 5분 · 1분)은 페이지가 들고, 요약은 늘 일봉 값을 읽는다.
   * 실시간(§19): 페이지가 열려 있는 동안 이 종목을 수집기에 요청한다(`watchLive` — 닫으면 거둔다). 머리의 현재가·등락은 수집기
   * 캐시 값(서버 10진 문자열, 등락 = 서버가 전일 종가로 계산)이고, 없으면 마지막 일봉 종가다.
   */
  import { untrack } from 'svelte';
  import type { DictionaryEntry } from '../../data/contracts';
  import { desk, lookupSymbol, watchLive, type LookupResult } from '../../data/client.svelte';
  import { SESSION_LABEL, type Session } from '../../data/live';
  import { chartPrefs } from './chartPrefs.svelte';
  import { isMarket, type ChartTf, type InstrumentSection, type InstrumentRequest } from '../../data/instrument';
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
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import LoadingNote from '../../widgets/state/LoadingNote.svelte';
  import PageFrame from '../PageFrame.svelte';
  import ChartTab from './ChartTab.svelte';
  import ConsensusTab from './ConsensusTab.svelte';
  import ResearchHistory from './ResearchHistory.svelte';
  import EvidenceTab from './EvidenceTab.svelte';
  import FinancialsTab from './FinancialsTab.svelte';
  import FlowTab from './FlowTab.svelte';
  import NewsTab from './NewsTab.svelte';
  import OverviewTab from './OverviewTab.svelte';
  import RollText from '../../widgets/RollText.svelte';
  import AnalysisRequestLine from './AnalysisRequestLine.svelte';
  import { InstrumentQuery } from './query.svelte';
  import RelationsTab from './RelationsTab.svelte';
  import { requestLine } from './request';
  import { AnalysisRequestTracker } from './requestTracker.svelte';
  import ScenariosTab from './ScenariosTab.svelte';
  import { setupFocus } from './setupFocus.svelte';
  import { field, priceText, signedPct } from './view';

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

  const TAB_LABEL: Record<string, string> = { financials: '재무', news: '공시·뉴스', flow: '수급·가격', consensus: '컨센서스', relations: '관계·섹터', evidence: '근거·품질' };

  const valid = $derived(isMarket(market) && !!symbol);
  const mkt = $derived(isMarket(market) ? market : null);

  const head = new InstrumentQuery<Extract<InstrumentRequest, { kind: 'overview' }>>();
  const section = new InstrumentQuery<Extract<InstrumentRequest, { kind: 'overview' }>>();
  const chart = new InstrumentQuery<Extract<InstrumentRequest, { kind: 'chart' }>>();
  const intraday = new InstrumentQuery<Extract<InstrumentRequest, { kind: 'chart' }>>();
  const bot = new InstrumentQuery<Extract<InstrumentRequest, { kind: 'bot' }>>();
  // 종합 탭이 함께 보이는 수급(국장 투자자 일별)·선정 품질(재무 구획) — 종합일 때만 받는다(ETag 304, 압축 수십 KB).
  const flowAux = new InstrumentQuery<Extract<InstrumentRequest, { kind: 'overview' }>>();
  const finAux = new InstrumentQuery<Extract<InstrumentRequest, { kind: 'overview' }>>();

  const headReq = $derived(mkt && symbol ? { kind: 'overview' as const, market: mkt, symbol, section: 'overview' as const } : null);
  const sectionReq = $derived(mkt && symbol && TAB_SECTION[tab] ? { kind: 'overview' as const, market: mkt, symbol, section: TAB_SECTION[tab] as InstrumentSection } : null);
  // 머리의 종가·등락도 일봉 겹침 값을 쓰므로 일봉은 탭과 관계없이 받는다(ETag 로 대부분 304).
  const chartReq = $derived(mkt && symbol ? { kind: 'chart' as const, market: mkt, symbol } : null);
  let tf = $state<ChartTf>('D1');
  let tfFor = '';
  $effect(() => {
    // 다른 종목이면 일봉으로. 셋업 검색에서 넘어온 강조도 그 종목을 보는 동안만.
    const key = `${market}/${symbol}`;
    if (key !== tfFor) {
      tfFor = key;
      tf = 'D1';
      setupFocus.retain(market, symbol);
    }
  });
  // 종목분석을 떠나면 셋업 강조를 잊는다(다음에 같은 종목을 열 때 남아 있지 않게).
  $effect(() => () => setupFocus.clear());
  const intradayReq = $derived(
    mkt && symbol && tf !== 'D1' ? { kind: 'chart' as const, market: mkt, symbol, tf, ext: chartPrefs.ext } : null,
  );
  // 이 종목을 보는 동안 수집기가 받아 온다(현재가·분봉·장외 세션) — 다른 종목이나 페이지를 떠나면 거둔다.
  $effect(() => {
    const m = mkt;
    const s = symbol;
    if (!m || !s) return;
    return watchLive(m, s, 2);
  });
  const liveQuote = $derived(desk.live && desk.live.market === mkt && desk.live.symbol === symbol ? desk.live.quote : null);
  const botReq = $derived(mkt && symbol ? { kind: 'bot' as const, market: mkt, symbol } : null);

  $effect(() => head.set(headReq));
  const flowAuxReq = $derived(mkt === 'KR' && symbol && tab === 'overview' ? { kind: 'overview' as const, market: mkt, symbol, section: 'flow' as const } : null);
  const finAuxReq = $derived(mkt && symbol && tab === 'overview' ? { kind: 'overview' as const, market: mkt, symbol, section: 'financials' as const } : null);
  $effect(() => flowAux.set(flowAuxReq));
  $effect(() => finAux.set(finAuxReq));
  const flowAuxBody = $derived.by(() => {
    const c = flowAux.state.env?.data.content ?? null;
    return c?.section === 'flow' ? c.body : null;
  });
  const finAuxBody = $derived.by(() => {
    const c = finAux.state.env?.data.content ?? null;
    return c?.section === 'financials' ? c.body : null;
  });
  $effect(() => section.set(sectionReq));
  $effect(() => chart.set(chartReq));
  $effect(() => intraday.set(intradayReq));
  const panel = $derived(tf === 'D1' ? chart.state : intraday.state);
  const panelReload = () => (tf === 'D1' ? chartReq && chart.reload(chartReq) : intradayReq && intraday.reload(intradayReq));
  $effect(() => bot.set(botReq));
  $effect(() => {
    const req = botReq;
    if (!req) return;
    const timer = setInterval(() => {
      if (document.visibilityState === 'visible') bot.reload(req);
    }, BOT_REFRESH_MS);
    return () => clearInterval(timer);
  });

  // 분석이 없거나 오래된 종목은 열면 한 번 분석 생성을 요청하고(§19.1 — 서버 판정 · 세션 안 중복 없음), 끝나면 분석을 다시 받는다.
  const analysisRequest = new AnalysisRequestTracker(() => {
    const h = untrack(() => headReq);
    const s = untrack(() => sectionReq);
    if (h) head.reload(h);
    if (s) section.reload(s);
  });
  $effect(() => {
    const m = mkt;
    const s = symbol;
    untrack(() => analysisRequest.set(m, s));
  });
  $effect(() => () => analysisRequest.stop());
  const reqLine = $derived(requestLine(analysisRequest.data, analysisRequest.postError, now.minute));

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
  const daily = $derived(chart.state.env?.data ?? null);
  const lastBar = $derived(daily?.bars?.at(-1) ?? null);
  const lastChange = $derived(daily?.overlays && daily.bars && daily.overlays.change_pct.length === daily.bars.length ? (daily.overlays.change_pct.at(-1) ?? null) : null);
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
          <span class="code mono">{symbol}</span>
          {#if field(identity, 'corp_class')}<span class="exch"><Term domain="exchange" code={field(identity, 'corp_class') as string} /></span>{/if}
          {#if typeof field(identity, 'sector') === 'string'}
            <button type="button" class="chip" onclick={openSector}>{field(identity, 'sector')}</button>
          {/if}
          {#if typeof field(identity, 'industry') === 'string'}<span class="alt">{field(identity, 'industry')}</span>{/if}
          {#if ref !== 'pending' && ref && altName(ref)}<span class="alt">{altName(ref)}</span>{/if}
          {#if ref === null && !displayName}<span class="note">{dictFailure ?? '종목 사전에 없음'}</span>{/if}
        </p>
        <p class="px-line">
          {#if liveQuote?.price}
            <span class="px tnum" use:tip={'수집기가 KIS 에서 받은 현재가(실시간 보기) — 등락은 전일 종가 대비'}><RollText text={priceText(liveQuote.price)} dir={Math.sign(liveQuote.change_pct ?? 0)} /></span>
            {#if liveQuote.change_pct !== null}<span class="chg tnum" class:up={liveQuote.change_pct > 0} class:down={liveQuote.change_pct < 0}>{signedPct(liveQuote.change_pct)}</span>{/if}
            <span class="dim tnum">{liveQuote.session ? SESSION_LABEL[liveQuote.session as Session] : '장 닫힘'}{liveQuote.price_received_at ? ` · ${kstStamp(liveQuote.price_received_at, now.minute)}` : ''}</span>
          {/if}
          {#if lastBar && !liveQuote?.price}
            <span class="px tnum">{priceText(lastBar.close)}</span>
            {#if lastChange !== null}<span class="chg tnum" class:up={lastChange > 0} class:down={lastChange < 0}>{signedPct(lastChange)}</span>{/if}
            <span class="dim tnum">{lastBar.date.slice(5, 7)}.{lastBar.date.slice(8, 10)} 종가{#if field(snap?.value ?? null, 'price_currency')} · {field(snap?.value ?? null, 'price_currency')}{/if}</span>
          {:else if headData && !headData.content && reqLine.kind === 'none'}
            <span class="dim">{headData.blank_reason ?? '분석 없음'}</span>
          {:else if !lastBar && !liveQuote?.price && (head.state.pending || chart.state.pending)}
            <LoadingNote label="시세·1단 분석" since={head.state.since ?? chart.state.since} />
          {/if}
          <AnalysisRequestLine line={reqLine} busy={analysisRequest.busy} onretry={() => void analysisRequest.ask()} />
          {#if botData?.current?.price}
            {@const cur = botData.current}
            <span class="dim tnum" class:warn={cur.stale === true} use:tip={cur.blank_reason ?? (cur.as_of ? `러너 기준가 ${kstStamp(cur.as_of, now.minute)}${cur.stale ? ' · 기준 시간 초과' : ''}` : null)}>러너 기준가 {cur.price ? priceText(cur.price) : '—'}</span>
          {/if}
          {#if botData}
            {#if botData.tracked === false}
              <span class="dim" use:tip={botData.tracked_blank_reason}>러너 유니버스 밖</span>
            {:else if botData.runtime_source.status !== 'READY'}
              <span class="dim" use:tip={botData.runtime_source.blank_reason}>러너 {say('runtimeSource', botData.runtime_source.status, botData.runtime_source.status)}</span>
            {:else}
              <span class="dim">
                러너 시나리오 {#if firstCard}{firstCard.slot} · <Term domain="candidateState" code={firstCard.candidate.state} />{#if botData.scenario_cards_total_count > 1} 외 {botData.scenario_cards_total_count - 1}{/if}{:else}없음{/if}
                · Shadow 보유 {botData.positions.length ? `${botData.positions.length}건` : '없음'}
              </span>
            {/if}
          {:else if bot.state.error}
            <span class="dim warn">러너 사실 — {describeError(bot.state.error)}</span>
          {/if}
        </p>
      </div>
    {/if}
  {/snippet}

  {#snippet above()}
    {#if mkt && symbol}
      {@const hs = head.state}
      {#if hs.error && !hs.env}<ErrorState error={hs.error} pending={hs.pending} onretry={() => headReq && head.reload(headReq)} />{/if}
      {#if headData && !headData.content}<Blank reason={headData.blank_reason} />{/if}
      <OverviewTab
        part="head"
        market={mkt}
        {symbol}
        body={overviewBody}
        chart={panel.env}
        daily={chart.state.env}
        chartError={panel.error}
        chartPending={panel.pending}
        chartSince={panel.since}
        headPending={head.state.pending}
        headSince={head.state.since}
        {tf}
        ontf={(next) => (tf = next)}
        bot={bot.state.env}
        newsHref={analysisPath(mkt, symbol, 'news')}
        flowHref={analysisPath(mkt, symbol, 'flow')}
        flow={flowAuxBody}
        financials={finAuxBody}
        live={desk.live && desk.live.market === mkt && desk.live.symbol === symbol ? desk.live : null}
        onchartretry={panelReload}
      />
    {/if}
  {/snippet}

  {#if market && symbol && !valid}
    <Blank reason="시장 {market} — 종목분석은 국장(KR)·미장(US)만(주소의 시장 값이 러너 어휘가 아님)" />
  {:else if mkt && symbol}
    {#if tab === 'overview'}
      <OverviewTab
        part="rest"
        market={mkt}
        {symbol}
        body={overviewBody}
        chart={panel.env}
        daily={chart.state.env}
        chartError={panel.error}
        chartPending={panel.pending}
        chartSince={panel.since}
        headPending={head.state.pending}
        headSince={head.state.since}
        {tf}
        ontf={(next) => (tf = next)}
        bot={bot.state.env}
        newsHref={analysisPath(mkt, symbol, 'news')}
        flowHref={analysisPath(mkt, symbol, 'flow')}
        flow={flowAuxBody}
        financials={finAuxBody}
        live={desk.live && desk.live.market === mkt && desk.live.symbol === symbol ? desk.live : null}
        onchartretry={panelReload}
      />
    {:else if tab === 'chart'}
      <ChartTab
        withChart={false}
        market={mkt}
        {symbol}
        body={overviewBody}
        chart={panel.env}
        chartError={panel.error}
        chartPending={panel.pending}
        chartSince={panel.since}
        {tf}
        ontf={(next) => (tf = next)}
        bot={bot.state.env}
        onchartretry={panelReload}
      />
    {:else if tab === 'scenarios'}
      <ScenariosTab market={mkt} {symbol} bot={bot.state.env} error={bot.state.error} pending={bot.state.pending} onretry={() => botReq && bot.reload(botReq)} />
    {:else}
      {@const s = section.state}
      {@const content = s.env?.data.content ?? null}
      {#if s.error}<ErrorState error={s.error} pending={s.pending} onretry={() => sectionReq && section.reload(sectionReq)} compact={!!s.env} />{/if}
      {#if s.env && !content}
        <Blank reason={s.env.data.blank_reason} />
      {:else if content?.section === 'financials'}
        <FinancialsTab body={content.body} market={mkt} {symbol} />
      {:else if content?.section === 'news'}
        <NewsTab body={content.body} market={mkt} {symbol} marks={overviewBody?.disclosure_marks ?? []} chartFrom={chart.state.env?.data.bars?.[0]?.date ?? null} />
      {:else if content?.section === 'flow'}
        <FlowTab body={content.body} market={mkt} />
      {:else if content?.section === 'consensus'}
        <ConsensusTab body={content.body} market={mkt} price={liveQuote?.price ?? lastBar?.close ?? null} />
      {:else if content?.section === 'relations'}
        <RelationsTab body={content.body} market={mkt} {symbol} />
      {:else if content?.section === 'evidence'}
        <EvidenceTab body={content.body} meta={s.env?.data.analysis ?? null} />
      {:else if !s.error}
        <SkLines lines={10} label={TAB_LABEL[tab] ?? null} since={s.since} />
      {/if}
      <!-- 보존된 연구 원문은 컨센서스 아래로(2026-10-11 — 의견·목표가가 먼저). -->
      {#if tab === 'consensus'}{#key `${mkt}:${symbol}`}<ResearchHistory market={mkt} {symbol} />{/key}{/if}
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

  .px-line {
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

  .code {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .chg {
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink2);
  }

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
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

  .dim {
    font-size: var(--fs-13);
    color: var(--ink3);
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
