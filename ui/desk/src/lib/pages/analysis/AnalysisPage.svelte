<script lang="ts">
  /**
   * 종목분석(§5.4, 2026-10-14 개편 — 명세 https://claude.ai/artifact/UpbAF6z6nDkY8Xj8bUehT2, D1 가 · D2 C · D3 가 · D4 가 · D5 가 승인).
   * "이 종목은 지금 어떤 상태이고, 봇은 이 종목을 어떻게 보고 있나" — 탭 9개 대신 한 문서:
   *   머리(이름 · 가격 · 봇 좌표) → 핵심 수치 띠 → 요약 3줄 → 차트(겹침 예산) | 오른쪽 레일(호가·체결 · 봇 · 내 포지션 — 페이지와 함께 올라감)
   *   → 절 탭(차트 바로 밑, 고정) → 지금 탭의 절 하나(2026-10-19 정민님 — 진짜 탭) → 근거 접힘. 주소의 마지막 칸 = 그 탭, `chart` = 차트 작업면.
   * 원천 = §19 조회 모델: 분석 정본(`ui.instrument_overview.v1`, 절마다 요청 — 절이 화면 가까이 올 때만) · lake 완료 일봉(`ui.instrument_chart.v1`) ·
   * 러너 사실(`ui.runtime_instrument.v1`) · 계획(`ui.symbol_plan.v1`) · 실시간(수집기). 시장은 주소(= 검색 결과의 analysis_market)가 정한다.
   * 2026-10-21 정보구조 v2(종목 · 종목분석): 맨 위 고정 탭 [차트 · 호가·체결 · 종목정보](스크롤해도 머리 밑에 붙어 따라온다) → 기본정보 한 줄
   * (이름 · ♥ · 현재가 · 등락 · 세션 · 수신 시각 · 섹터 칩) → 그 탭. 차트 = 차트 크게 + 오른쪽 레일(호가 · 셋업 · 관리), 호가·체결 = 10단 호가 ·
   * 장중 투자자 수급 · 프로그램, 종목정보 = 절 목차 + 지금 절(요약 · 실적·밸류 · 사업/ETF 구성 · 수급·주주 · 섹터 · 공시·뉴스·일정) + 근거.
   * 주소 칸 = `chart` · `book` · 절 id(nav.ts ANALYSIS_TABS). 차트 작업면(전체 화면)은 차트의 [크게]가 연다(주소 없음). 화면 재설계는 v2 2단계.
   * 화면은 값을 만들지 않는다: 없는 값은 서버 사유·공백 줄. 머리의 현재가·등락은 수집기 값(서버 10진 문자열, 등락 = 서버가 전일 종가로 계산)이고,
   * 없으면 마지막 일봉 종가다. 닫힌 장에서 서버 등락이 0 이면(직전 세션이 아니라 오늘 기준) 0.00% 를 그리지 않는다(명세 문제 15).
   */
  import { tick, untrack } from 'svelte';
  import type { DictionaryEntry } from '../../data/contracts';
  import { desk, lookupSymbol, requestRuntime, watchLive, type LookupResult } from '../../data/client.svelte';
  import type { RuntimePositionEnvelope } from '../../data/runtime';
  import { sessionRow } from '../../data/marketSession';
  import { countdownText, lotCallouts, msUntilLocal, type LotEvent } from './chartV2';
  import { SESSION_LABEL, TIER_LABEL, VENUE_LABEL, type Session } from '../../data/live';
  import { NO_REASON } from '../../blank';
  import { isMarket, type ChartTf, type InstrumentRequest, type InstrumentSection } from '../../data/instrument';
  import { currentError, describeError, type FetchError } from '../../data/protocol';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { ANALYSIS_TABS, analysisPath, analysisTop, tabPath } from '../../nav';
  import { now } from '../../now.svelte';
  import { router } from '../../router.svelte';
  import InterestHeart from '../../shell/InterestHeart.svelte';
  import { overlays } from '../../shell/overlay.svelte';
  import { recent } from '../../shell/recent.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Sheet from '../../shell/Sheet.svelte';
  import FactList, { type Fact } from '../../widgets/FactList.svelte';
  import RollText from '../../widgets/RollText.svelte';
  import Term from '../../widgets/Term.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import LoadingNote from '../../widgets/state/LoadingNote.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import { failureText } from '../../data/progress';
  import ValueView from '../brief/ValueView.svelte';
  import PageFrame from '../PageFrame.svelte';
  import AnalysisRequestLine from './AnalysisRequestLine.svelte';
  import BusinessFacts from './blocks/BusinessFacts.svelte';
  import ConsensusBlock from './blocks/ConsensusBlock.svelte';
  import DilutionBlock from './blocks/DilutionBlock.svelte';
  import EarningsDateBlock from './blocks/EarningsDateBlock.svelte';
  import FinancialsPanel from './blocks/FinancialsPanel.svelte';
  import EvidenceBlock from './blocks/EvidenceBlock.svelte';
  import FundComposition from './blocks/FundComposition.svelte';
  import FundHoldersBlock from './blocks/FundHoldersBlock.svelte';
  import MarketFlowBlock from './blocks/MarketFlowBlock.svelte';
  import NewsBlock from './blocks/NewsBlock.svelte';
  import OwnershipBlock from './blocks/OwnershipBlock.svelte';
  import ResearchFold from './blocks/ResearchFold.svelte';
  import SectorPlace from './blocks/SectorPlace.svelte';
  import UsResearchBlock from './blocks/UsResearchBlock.svelte';
  import ValuationBlock from './blocks/ValuationBlock.svelte';
  import ChartWorkspace from './chart/ChartWorkspace.svelte';
  import ChartPanel from './ChartPanel.svelte';
  import OrderTicket from './OrderTicket.svelte';
  import { chartPrefs } from './chartPrefs.svelte';
  import { FLOW_INTRADAY_POLL_MS, FLOW_INTRADAY_IDLE_POLL_MS } from '../../data/flowIntraday';
  import SummaryLines from './head/SummaryLines.svelte';
  import { PlanTracker } from './plan.svelte';
  import { SellSlotTracker, chartSlots } from './sellSlotChart.svelte';
  import { deskPatternLevels, mergeLevels, planBoxes, planLevels, runnerZoneBox } from './planView';
  import { InstrumentQuery } from './query.svelte';
  import AnalysisRail from './rail/AnalysisRail.svelte';
  import BookTab from './BookTab.svelte';
  import InfoGlance from './InfoGlance.svelte';
  import ReportCover from './report/ReportCover.svelte';
  import ReportLine from './report/ReportLine.svelte';
  import SectionValues from './report/SectionValues.svelte';
  import { ReportDataTracker, sectionValues } from './report/reportData.svelte';
  import ReportTable from './report/ReportTable.svelte';
  import ReportStatus from './report/ReportStatus.svelte';
  import { ReportTracker } from './report/report.svelte';
  import EntryOpinion from './report/EntryOpinion.svelte';
  import { OpinionTracker } from './report/opinion.svelte';
  import { plainWords } from './plainWords';
  import { requestLine } from './request';
  import { AnalysisRequestTracker } from './requestTracker.svelte';
  import LazySection from './sections/LazySection.svelte';
  import SectionIndex from './sections/SectionIndex.svelte';
  import { fundClassOf, isSectionId, LIVE_TABLES, SECTION_DEFS, sectionDef, sectionDomId, sectionsFor, type SectionId, type SectionNeed } from './sections/sections';
  import JudgeGrid from './JudgeGrid.svelte';
  import { setupFocus } from './setupFocus.svelte';
  import { defaultSetupKey, focusIn } from './setups';
  import type { SetupItem } from '../../data/setups';
  import SummaryPanel from './SummaryPanel.svelte';
  import Tabs from '../../widgets/Tabs.svelte';
  import { ANALYSIS_KEY_LABELS, field, levelsOf, numberText, priceText, signedPct } from './view';

  let { tab, market, symbol }: { tab: string; market: string | null; symbol: string | null } = $props();

  /** 러너가 게시를 바꾸는 박자 — 페이지가 열려 있는 동안 러너 사실을 이만큼마다 다시 확인한다(ETag 로 대부분 304). */
  const BOT_REFRESH_MS = 15_000;

  const valid = $derived(isMarket(market) && !!symbol);
  const mkt = $derived(isMarket(market) ? market : null);

  type SectionReq = Extract<InstrumentRequest, { kind: 'overview' }>;
  const head = new InstrumentQuery<SectionReq>();
  const chart = new InstrumentQuery<Extract<InstrumentRequest, { kind: 'chart' }>>();
  const intraday = new InstrumentQuery<Extract<InstrumentRequest, { kind: 'chart' }>>();
  const bot = new InstrumentQuery<Extract<InstrumentRequest, { kind: 'bot' }>>();
  // 절 본문 — 절이 화면 가까이 올 때(또는 주소가 그 절을 가리킬 때) 그 절이 읽는 본문만 받는다.
  const fin = new InstrumentQuery<SectionReq>();
  const news = new InstrumentQuery<SectionReq>();
  const flow = new InstrumentQuery<SectionReq>();
  const cons = new InstrumentQuery<SectionReq>();
  const rel = new InstrumentQuery<SectionReq>();
  const evid = new InstrumentQuery<SectionReq>();
  // 펀드 · ETF 보유(N-PORT, §26.1 · 26.2) — 주주 · 수급 두 절이 이 한 요청을 나눠 쓴다. 국장은 원천 수집 전이라 묻지 않는다(공백).
  const funds = new InstrumentQuery<Extract<InstrumentRequest, { kind: 'fundHolders' }>>();
  // ETF 구성(§26.3) — 심볼 마스터가 펀드로 적은 종목에서 그 절이 화면 가까이 올 때 한 번. 국장 ETF 는 원천 수집 전이라 묻지 않는다.
  const fundView = new InstrumentQuery<Extract<InstrumentRequest, { kind: 'fund' }>>();
  // 장중 수급(DESK-1018 C6) — 머리 핵심 수치 띠의 한 줄과 수급·시장 절의 패널이 이 한 요청을 나눠 쓴다.
  const flowNow = new InstrumentQuery<Extract<InstrumentRequest, { kind: 'flowIntraday' }>>();
  const plan = new PlanTracker();
  // 매도 자리(T2.5 `ui.sell_slot.v1`) — 차트의 수량별 손절선 · 손절선 가까움 · 걸린 매도의 원천. 러너 보유 로트가 있을 때만 묻는다.
  const sellSlots = new SellSlotTracker();
  // 기업 리포트(`ui.company_report.v1`, D1 가) — 리포트 줄이 있는 절이 화면 가까이 올 때 받는다. 요청(POST)은 [리포트 받기]로만.
  const report = new ReportTracker();
  // AI 진입 조언(`ui.entry_opinion.v1`, FIX-1025 E15) — 요약 탭이 열려 있을 때 상태만 받는다. 요청(POST)은 단추로만.
  const opinion = new OpinionTracker();
  // 절 값(G15 '지금 값', `ui.company_report_data.v1`) — 리포트 배치 절이 화면 가까이 올 때 그 절만(같은 틱의 절은 한 요청).
  const values = new ReportDataTracker();

  // ── 어떤 본문을 받을지 — 종목이 바뀌면 처음부터. 국장은 첫 화면 핵심 수치 띠가 투자자 금액을 읽어 수급 본문을 바로 받는다.
  const NONE: Record<SectionNeed, boolean> = { financials: false, news: false, flow: false, consensus: false, relations: false, evidence: false, report: false, nport: false, fund: false };
  let need = $state<Record<SectionNeed, boolean>>({ ...NONE });
  let needFor = '';
  /** 이 종목의 필요 목록으로 — 종목이 바뀐 첫 부름만 비운다(효과 · 절의 `onneed` 어느 쪽이 먼저 돌아도 같은 결과). */
  function needsOf(key: string) {
    if (key === needFor) return;
    needFor = key;
    need = { ...NONE, flow: market === 'KR' };
  }
  $effect(() => needsOf(`${market}/${symbol}`));
  function onneed(id: SectionId) {
    needsOf(`${market}/${symbol}`);
    // 펀드의 회사 전용 절은 접혀 본문을 받지 않는다(§26.3 — 주소로 바로 온 경우도).
    if (foldOf(id)) return;
    // 부분마다 지금 값 — 표지(투자 요약)는 리포트 문서의 절이라 빼고, 펀드면 회사 전용 부분(희석·오버행)도 뺀다.
    for (const p of sectionDef(id).parts) if (p.report !== 'cover' && !partFold(p.report)) values.need(mkt, symbol, p.report);
    // 섹터 탭의 피어 비교 = 밸류에이션 절 값의 피어 표.
    if (id === 'sector') values.need(mkt, symbol, 'valuation');
    const add = sectionDef(id).needs.filter((n) => !need[n]);
    if (!add.length) return;
    const next = { ...need };
    for (const n of add) next[n] = true;
    need = next;
  }

  const reqOf = (section: InstrumentSection, on: boolean): SectionReq | null => (mkt && symbol && on ? { kind: 'overview', market: mkt, symbol, section } : null);
  const headReq = $derived(reqOf('overview', true));
  const finReq = $derived(reqOf('financials', need.financials));
  const newsReq = $derived(reqOf('news', need.news));
  const flowReq = $derived(reqOf('flow', need.flow));
  const consReq = $derived(reqOf('consensus', need.consensus));
  const relReq = $derived(reqOf('relations', need.relations));
  const evidReq = $derived(reqOf('evidence', need.evidence));
  const fundsReq = $derived(mkt === 'US' && symbol && need.nport ? { kind: 'fundHolders' as const, market: mkt, symbol } : null);
  $effect(() => head.set(headReq));
  $effect(() => fin.set(finReq));
  $effect(() => news.set(newsReq));
  $effect(() => flow.set(flowReq));
  $effect(() => cons.set(consReq));
  $effect(() => rel.set(relReq));
  $effect(() => evid.set(evidReq));
  $effect(() => funds.set(fundsReq));
  const flowNowReq = $derived(mkt && symbol ? { kind: 'flowIntraday' as const, market: mkt, symbol } : null);
  $effect(() => flowNow.set(flowNowReq));
  // WS 주제가 없는 요청 모델(alert feed 와 같은 길): 탭이 보이는 동안 정규장이면 15초, 그 밖은 5분마다 다시 묻는다(바뀌지 않았으면 304).
  $effect(() => {
    const req = flowNowReq;
    if (!req) return;
    let last = Date.now();
    const timer = setInterval(() => {
      if (document.visibilityState !== 'visible') return;
      const every = untrack(() => flowNow.state.env?.data.in_session) === true ? FLOW_INTRADAY_POLL_MS : FLOW_INTRADAY_IDLE_POLL_MS;
      if (Date.now() - last < every) return;
      last = Date.now();
      flowNow.reload(req);
    }, FLOW_INTRADAY_POLL_MS);
    return () => clearInterval(timer);
  });
  $effect(() => {
    plan.set(mkt, symbol);
  });
  $effect(() => {
    report.set(need.report ? mkt : null, need.report ? symbol : null);
  });
  $effect(() => () => report.dispose());
  $effect(() => {
    const on = activeSection === 'summary';
    opinion.set(on ? mkt : null, on ? symbol : null);
  });
  $effect(() => () => opinion.dispose());
  $effect(() => () => values.dispose());
  const rep = $derived(report.data?.report ?? null);

  /**
   * 절 머리의 갱신 표지(정민님 10-19 "왜 나왔다가 안 나왔다") — 다시 받는 동안 · 다시 받기 실패 · 본문 없는 응답에도 절은 직전 값을 그대로
   * 그리고, 그 사실만 작은 표지로(사유는 툴팁). 절이 읽는 조회 본문(`needs`)과 그 절의 리포트 절 값을 본다.
   */
  function refreshMark(id: SectionId): { tone: 'ok' | 'warn'; text: string; tip?: string | null } | null {
    const byNeed: Partial<Record<SectionNeed, InstrumentQuery<SectionReq>>> = { financials: fin, news, flow, consensus: cons, relations: rel, evidence: evid };
    const qs = sectionDef(id).needs.flatMap((n) => (byNeed[n] ? [byNeed[n]] : []));
    const slots = sectionDef(id).parts.flatMap((p) => {
      const v = values.slot(mkt, symbol, p.report);
      return v?.status === 'ready' ? [v] : [];
    });
    const failed = [
      ...qs.flatMap((q) => (q.state.env && q.state.error ? [q.state.error.message] : [])),
      ...slots.flatMap((v) => (v.status === 'ready' && v.refreshError ? [v.refreshError.message] : [])),
    ];
    if (failed.length) return { tone: 'warn', text: '갱신 실패 · 직전 값', tip: failed.join(' · ') };
    const stale = qs.flatMap((q) => (q.state.env && q.state.stale ? [q.state.stale] : []));
    if (stale.length) return { tone: 'ok', text: '갱신 중 · 직전 값', tip: stale.join(' · ') };
    if (qs.some((q) => q.state.env && q.state.pending) || slots.some((v) => v.status === 'ready' && v.refreshing)) return { tone: 'ok', text: '갱신 중', tip: '새 값을 받는 중 — 받을 때까지 직전 값을 보임' };
    return null;
  }
  /** 리포트 재무상태표 · 이익의 질(절 값, 5개 연도)이 값으로 그리는 계정 → 위 재무제표 연간 보기에서 빼는 행(한 사실 한 곳). */
  const STMT_SAME: Readonly<Record<string, Readonly<Record<string, string>>>> = {
    balance_sheet: { cash_and_equivalents: 'cash_and_equivalents', total_assets: 'total_assets', total_equity: 'total_equity' },
    earnings_quality: { debt_ratio: 'debt_ratio_pct', current_ratio: 'current_ratio_pct' },
  };
  const stmtElsewhere = $derived.by(() => {
    const out = new Set<string>();
    const slot = values.slot(mkt, symbol, 'statements');
    if (slot?.status !== 'ready') return out;
    for (const [tableId, map] of Object.entries(STMT_SAME)) {
      const t = slot.data.tables.get(tableId);
      if (!t || t.blank) continue;
      for (const r of t.rows) if (map[r.id] && r.cells.some((c) => c.evidence_id !== null)) out.add(map[r.id]);
    }
    return out;
  });
  /** 컨센서스 표(리포트 절 값 — 수정 추이 · 서프라이즈) 중 값이 하나라도 있는 것. 없으면 null(컨센서스 블록의 한 줄이 원인을 말한다). */
  const CONSENSUS_TABLES = ['consensus_revisions', 'earnings_surprises'];
  const consTables = $derived.by(() => {
    const slot = values.slot(mkt, symbol, 'earnings');
    if (slot?.status !== 'ready') return null;
    const v = sectionValues(slot.data, 'earnings');
    const tables = CONSENSUS_TABLES.flatMap((id) => {
      const t = v.tables.get(id);
      return t && !t.blank && t.rows.some((r) => r.cells.some((c) => c.evidence_id !== null)) ? [t] : [];
    });
    return tables.length ? { tables, evidence: v.evidence } : null;
  });

  // 머리의 종가·등락도 일봉 겹침 값을 쓰므로 일봉은 늘 받는다(ETag 로 대부분 304).
  let tf = $state<ChartTf>('D1');
  /** 앵커드 VWAP 의 고른 봉(종목 · 봉 단위마다 하나, 서버 `avwap_anchor`) — 다른 종목 · 봉 단위로 가면 쓰지 않는다. */
  let anchor = $state<{ key: string; ts: number } | null>(null);
  const anchorKey = $derived(`${market}/${symbol}/${tf}`);
  const anchorTs = $derived(anchor && anchor.key === anchorKey ? anchor.ts : null);
  const chartReq = $derived(mkt && symbol ? { kind: 'chart' as const, market: mkt, symbol, ...(tf === 'D1' && anchorTs !== null ? { avwapAnchor: anchorTs } : {}) } : null);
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
  const intradayReq = $derived(mkt && symbol && tf !== 'D1' ? { kind: 'chart' as const, market: mkt, symbol, tf, ext: chartPrefs.ext, ...(anchorTs !== null ? { avwapAnchor: anchorTs } : {}) } : null);
  // 이 종목을 보는 동안 수집기가 받아 온다(현재가·분봉·장외 세션) — 다른 종목이나 페이지를 떠나면 거둔다.
  $effect(() => {
    const m = mkt;
    const s = symbol;
    if (!m || !s) return;
    return watchLive(m, s, 2);
  });
  const live = $derived(desk.live && desk.live.market === mkt && desk.live.symbol === symbol ? desk.live : null);
  const liveQuote = $derived(live?.quote ?? null);
  const botReq = $derived(mkt && symbol ? { kind: 'bot' as const, market: mkt, symbol } : null);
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

  // 분석이 없거나 오래된 종목은 열면 한 번 분석 생성을 요청하고(§19.1 — 서버 판정 · 세션 안 중복 없음), 끝나면 받은 본문을 다시 받는다.
  const analysisRequest = new AnalysisRequestTracker(() => {
    const reqs: [InstrumentQuery<SectionReq>, SectionReq | null][] = untrack(() => [
      [head, headReq],
      [fin, finReq],
      [news, newsReq],
      [flow, flowReq],
      [cons, consReq],
      [rel, relReq],
      [evid, evidReq],
    ]);
    for (const [q, r] of reqs) if (r) q.reload(r);
    // 리포트 절 값도 새 세대로 — 받은 값은 둔 채 다시 받는다(갱신 중 빈 절 금지).
    untrack(() => {
      const visible = sectionDef(activeSection).parts.map((p) => p.report).filter((r) => r !== 'cover');
      values.refresh(mkt, symbol, activeSection === 'sector' ? [...visible, 'valuation'] : visible);
    });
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
    let alive = true;
    const key = `${m}/${s}`;
    if (key !== lookedUp) lookup = 'pending';
    lookedUp = key;
    lookupSymbol(m, s).then((found) => {
      if (alive) lookup = found;
    });
    return () => {
      alive = false;
    };
  });
  const ref = $derived(lookup === 'pending' ? 'pending' : lookup.ref);
  const dictFailure = $derived.by(() => {
    if (lookup === 'pending' || lookup.dictionary === 'ready') return null;
    const error = currentError(desk.dictionary);
    return error ? `사전 조회 실패 — ${describeError(error)}` : '사전 조회 실패 — 사전을 아직 받지 못함';
  });

  // ── 본문 ──
  const headData = $derived(head.state.env?.data ?? null);
  const identity = $derived(headData?.identity ?? null);
  const overviewBody = $derived(headData?.content?.section === 'overview' ? headData.content.body : null);
  const daily = $derived(chart.state.env?.data ?? null);
  const lastBar = $derived(daily?.bars?.at(-1) ?? null);
  const lastChange = $derived(daily?.overlays && daily.bars && daily.overlays.change_pct.length === daily.bars.length ? (daily.overlays.change_pct.at(-1) ?? null) : null);
  const displayName = $derived(
    (ref !== 'pending' && ref?.name) || headData?.name || (typeof field(identity, 'name') === 'string' ? (field(identity, 'name') as string) : null),
  );
  /** 심볼 마스터가 펀드(ETF · ETP)로 적은 종목의 그 종류 코드(plan/UI.md §26.3) — 미상은 null(보통 종목 화면, 접지 않음). */
  const fundClass = $derived(fundClassOf(headData?.instrument_class ?? null));
  const fundViewReq = $derived(mkt === 'US' && symbol && fundClass && need.fund ? { kind: 'fund' as const, market: mkt, symbol, top: 25 } : null);
  $effect(() => fundView.set(fundViewReq));
  /** 펀드의 회사 전용 절 한 줄 — 회사가 아니면 null(절을 그대로 그린다). */
  function foldOf(id: SectionId): string | null {
    if (!fundClass || !sectionDef(id).company) return null;
    return `${say('instrumentClass', fundClass, fundClass)} — 회사가 아니라 펀드라서 이 절의 항목이 해당하지 않음 · 보유 종목은 'ETF 구성' 절(심볼 마스터가 적은 종류 기준)`;
  }
  /** 합친 절 안의 회사 전용 부분(수급·주주의 희석·오버행) — 펀드면 그 부분만 한 줄. */
  function partFold(reportId: string): string | null {
    if (!fundClass || !SECTION_DEFS.some((d) => d.parts.some((p) => p.report === reportId && p.company))) return null;
    return `${say('instrumentClass', fundClass, fundClass)} — 회사가 아니라 펀드라서 이 항목이 해당하지 않음(심볼 마스터가 적은 종류 기준)`;
  }
  /**
   * 지금 탭(2026-10-19 정민님 — 진짜 탭: 그 절만 보인다) — 주소의 절이 이 종목의 탭이면 그것, 펀드의 '사업' 주소는 'ETF 구성',
   * 그 밖(`overview` · `chart` · 근거 · 옛 주소)은 요약.
   */
  const activeSection = $derived.by<SectionId>(() => {
    const tabs = sectionsFor(fundClass !== null);
    const hit = tabs.find((d) => d.id === tab);
    if (hit) return hit.id;
    if (tab === 'business' && fundClass) return 'fund';
    return 'summary';
  });
  /** 지금 탭의 리포트 절(문서 순서) — 같은 받는 중 · 실패 줄은 앞 절 하나만 쓴다(`values.echoes`, 정민님 10-20). */
  const tabParts = $derived(sectionDef(activeSection).parts.map((p) => p.report));
  /** 근거 접힘(탭 밖, 탭 본문 아래) — 펼치면 그 본문을 받는다. 주소가 근거면 펼친다. */
  let evidOpen = $state(false);
  const botData = $derived(bot.state.env?.data ?? null);
  const finBody = $derived.by(() => {
    const c = fin.state.env?.data.content ?? null;
    return c?.section === 'financials' ? c.body : null;
  });
  const newsBody = $derived.by(() => {
    const c = news.state.env?.data.content ?? null;
    return c?.section === 'news' ? c.body : null;
  });
  const flowBody = $derived.by(() => {
    const c = flow.state.env?.data.content ?? null;
    return c?.section === 'flow' ? c.body : null;
  });
  const consBody = $derived.by(() => {
    const c = cons.state.env?.data.content ?? null;
    return c?.section === 'consensus' ? c.body : null;
  });
  const relBody = $derived.by(() => {
    const c = rel.state.env?.data.content ?? null;
    return c?.section === 'relations' ? c.body : null;
  });
  const evidBody = $derived.by(() => {
    const c = evid.state.env?.data.content ?? null;
    return c?.section === 'evidence' ? c.body : null;
  });

  /**
   * 닫힌 장의 등락(명세 문제 15) — 서버 시세가 오늘 기준이라 0 이면 직전 세션 등락이 아니다. 그때 마지막 일봉 종가가 같은 가격이면 그 일봉의
   * 등락(서버 겹침 값)이 직전 세션 등락이고, 다르면(일봉이 아직 적재 전) 등락을 그리지 않고 이유를 툴팁에 둔다.
   */
  const closedChange = $derived.by((): { pct: number | null; why: string | null } | null => {
    const q = liveQuote;
    if (!q?.price || q.session !== null || q.change_pct !== 0) return null;
    if (lastBar && Number(lastBar.close) === Number(q.price) && lastChange !== null) return { pct: lastChange, why: `직전 세션(${lastBar.date}) 종가 대비 — 마지막 일봉` };
    return { pct: null, why: '장이 닫혀 시세의 등락이 오늘 기준(0)이다 — 직전 세션 등락은 그 일봉이 적재된 뒤 보인다' };
  });

  // ── 차트 레벨: 봇 레벨(러너 시나리오·보유)은 늘, 계획 자리·패턴 시나리오·참고 레벨은 [차트 읽기]일 때(D3 가) ──
  const planData = $derived(plan.data);
  $effect(() => {
    const held = (botData?.positions.length ?? 0) > 0;
    const m = mkt;
    const s = symbol;
    untrack(() => sellSlots.set(m, s, held, BOT_REFRESH_MS));
  });
  $effect(() => () => sellSlots.stop());
  const botLevels = $derived(botData ? levelsOf(botData.scenario_cards, botData.positions, chartSlots(sellSlots.env)) : []);
  /**
   * 머리 가격 앞 점(정민님 10-19 "가격 한 줄, 위에") — 색 = 수집기 상태: 받는 중(LIVE)이고 장이 열려 있으면 live, 수집 실패면 fail, 그 밖(받아 오는 중 ·
   * 자리 없음 · 장 닫힘 · 실시간 없음)은 stale. 경로 · 수신 · 거래소 호가 시각 · 일봉 기준은 점 툴팁(보이는 줄 아님). 호가는 호가 칸에만.
   */
  const liveDot = $derived.by(() => {
    const w = live?.watch ?? null;
    const q = liveQuote;
    const state = w?.state === 'FAILING' ? 'fail' : w?.state === 'LIVE' && q?.price && q.session !== null ? 'live' : 'stale';
    const status = w
      ? `${TIER_LABEL[w.tier] ?? w.tier} · ${w.state === 'LIVE' ? '받는 중' : w.state === 'STARTING' ? '수집기가 받아 오는 중' : w.state === 'FAILING' ? `수집 실패 — ${w.detail ?? NO_REASON}` : '대기'}`
      : desk.liveError && desk.liveKey === `${mkt}/${symbol}`
        ? `실시간 보기 불가 — ${desk.liveError.message}`
        : (live?.watch_blank_reason ?? '실시간 대기');
    const text = [
      status,
      q?.price_received_at ? `수신 ${kstStamp(q.price_received_at, now.minute)}` : null,
      q?.quoted_at ? `거래소 호가 시각 ${kstStamp(q.quoted_at, now.minute)}` : null,
      lastBar ? `일봉 ${lastBar.date.slice(5, 10)}까지` : null,
    ]
      .filter((l): l is string => l !== null)
      .join(' · ');
    return { state, text };
  });
  /** 머리 세션 글자 — '프리마켓 · 나스닥'(장소 = 수집기 watch, 없으면 시세의 장소). */
  const sessionText = $derived.by(() => {
    const q = liveQuote;
    if (!q) return null;
    const venue = live?.watch?.venue ?? q.venue;
    return `${q.session ? SESSION_LABEL[q.session as Session] : '장 닫힘'}${venue ? ` · ${VENUE_LABEL[venue] ?? venue}` : ''}`;
  });
  /** 위 머리(이름 · 가격 줄) — 목차가 화면 밖으로 나간 것을 보고 한 줄로 접는다. */
  let symEl = $state<HTMLElement | null>(null);
  /** 접힌 머리의 값 — 위 머리와 같은 값(실시간 현재가, 없으면 마지막 일봉 종가). */
  const foldedHead = $derived.by(() => {
    if (!symbol) return null;
    const pct = liveQuote?.price ? (closedChange ? closedChange.pct : liveQuote.change_pct) : lastChange;
    const price = liveQuote?.price ?? lastBar?.close ?? null;
    return { name: displayName ?? symbol, price: price ? priceText(price) : null, change: pct, changeText: pct !== null && pct !== undefined ? signedPct(pct) : null };
  });
  const tech = $derived(overviewBody?.technicals.value ?? null);
  /** 일봉 차트 겹침의 가치 영역(서버 `volume_profile.value_area` — 분석 정본 vp_poc · vp_vah · vp_val 과 같은 함수, 차트가 받은 봉으로). */
  const dailyValueArea = $derived(chart.state.env?.data.overlays?.volume_profile?.value_area ?? null);
  const refLevels = $derived.by(() => {
    const out: { key: string; price: string; label: string; tone: 'ref' }[] = [];
    const add = (k: string, label: string, chartValue: number | null = null) => {
      const v = chartValue ?? field(tech, k);
      if (typeof v === 'number' && Number.isFinite(v)) out.push({ key: `ref:${k}`, price: String(v), label: `${label} ${numberText(v)}`, tone: 'ref' });
    };
    // 거래 집중 · 가치 영역 = 일봉 차트 겹침 값이 먼저(같은 함수 · 지금 받은 봉), 없으면 분석 정본 기술지표.
    add('vp_poc', '거래 집중', dailyValueArea?.poc ?? null);
    add('vp_vah', '가치 영역 위', dailyValueArea?.vah ?? null);
    add('vp_val', '가치 영역 아래', dailyValueArea?.val ?? null);
    add('supply_zone_hi', '위 매물대 위');
    add('supply_zone_lo', '위 매물대 아래');
    add('prior_high', '전일 고가');
    add('prior_low', '전일 저가');
    return out;
  });
  const readingLevels = $derived(mergeLevels(mergeLevels(planLevels(planData?.chart.lines ?? []), deskPatternLevels(planData?.desk_pattern ?? null)), refLevels));
  const runnerZone = $derived(botData?.structure_zone ?? null);
  const planZones = $derived([...runnerZoneBox(runnerZone, panel.env?.data.bars ?? []), ...planBoxes(planData, panel.env?.data.bars ?? [])]);
  const marks = $derived(
    tf === 'D1'
      ? (overviewBody?.disclosure_marks
          .filter((m) => m.date !== null)
          .map((m) => ({
            id: m.id,
            date: m.date as string,
            label: m.title ?? m.id,
            // 러너 공시 규칙의 강한 효과(G12 — 목록 칩과 같은 값).
            hard: (m.kernel?.effects ?? []).some((e) => e === 'BLOCKS_ENTRY' || e === 'EXITS' || e === 'FREEZES'),
          })) ?? [])
      : [],
  );

  // ── 셋업(정민님 10-19) — 오른쪽 패널의 셋업 줄을 고르면 차트가 그 셋업 도형으로. 일봉 겹침(`overlays.setups`)만 셋업을 싣는다.
  const dailySetups = $derived(daily?.tf === 'D1' ? (daily.overlays?.setups ?? null) : null);
  const focusTarget = $derived(setupFocus.of(mkt, symbol));
  /** 그리는 셋업 — 고른 셋업이 이 겹침에 있으면 그것, 아니면 서버 순서의 첫 살아 있는 셋업(차트 칸과 같은 규칙). */
  const selectedSetup = $derived(focusTarget && focusIn(dailySetups, focusTarget.key) ? focusTarget.key : defaultSetupKey(dailySetups?.items));
  function pickSetup(item: SetupItem) {
    if (!mkt || !symbol) return;
    setupFocus.set(mkt, symbol, item);
    // 셋업은 일봉 겹침 — 다른 봉 단위를 보고 있었으면 일봉으로.
    if (tf !== 'D1') tf = 'D1';
  }

  function openEvent(id: string) {
    if (mkt && symbol) overlays.open('modal', { type: 'instrumentEvent', market: mkt, symbol, id });
  }

  // 연 종목을 최근 목록에 남긴다(사전에서 찾은 종목만 — 이름을 지어내지 않는다).
  $effect(() => {
    const found = ref;
    if (found && found !== 'pending' && found.analysis_market) {
      const entry = { ...found, analysis_market: found.analysis_market };
      untrack(() => recent.addSymbol(entry));
    }
  });
  const recentSymbols = $derived(recent.symbols());

  /** 머리 분류 이름(G10) — 백엔드 한국어 이름(국장 = KIS 이름, 미장 = 선언 매핑), 없으면 생산자 분류 원문과 그 이유(툴팁). */
  function className(key: 'sector' | 'industry'): { text: string; tip: string | null } | null {
    const raw = field(identity, key);
    if (typeof raw !== 'string') return null;
    const ko = field(identity, `${key}_name`);
    if (typeof ko === 'string') return { text: ko, tip: ko !== raw ? `분류 원문 ${raw}` : null };
    const why = field(identity, `${key}_name_blank_reason`);
    return { text: raw, tip: typeof why === 'string' ? why : null };
  }

  const sectorName = $derived(className('sector'));
  const industryName = $derived(className('industry'));

  // 폰 머리(정민님 10-26): 이름 · 큰 가격 · 한 줄 — 나머지 분류 칸은 시트(데스크 머리의 칩 · 글자와 같은 값).
  const phone = $derived(viewport.narrow);
  let infoOpen = $state(false);
  const headFacts = $derived.by<Fact[]>(() => {
    const out: Fact[] = [{ label: '종목 코드', value: symbol }];
    const venue = field(identity, 'corp_class');
    if (typeof venue === 'string') out.push({ label: '거래소', value: say('exchange', venue, venue) });
    if (headData?.instrument_class && headData.instrument_class !== 'STOCK') out.push({ label: '종목 종류', value: say('instrumentClass', headData.instrument_class, headData.instrument_class), hint: '심볼 마스터가 적은 종목 종류' });
    if (sectorName) out.push({ label: '섹터', value: sectorName.text, hint: sectorName.tip });
    if (industryName) out.push({ label: '업종', value: industryName.text, hint: industryName.tip });
    const alt = ref !== 'pending' && ref ? altName(ref) : null;
    if (alt) out.push({ label: '다른 이름', value: alt });
    return out;
  });

  // 주문 상자(§9-6 · 정민님 10-19 변경 5)가 펼칠 때 미리 채울 값 — 손절선은 러너 시나리오 · 보유의 손절 자리(서버 레벨), 지정가는 실시간 현재가.
  const orderPrefill = $derived({ stop: botLevels.find((l) => l.tone === 'stop')?.price ?? null, price: liveQuote?.price ?? lastBar?.close ?? null });

  function openSector(e: Event) {
    if (mkt && typeof field(identity, 'sector') === 'string') {
      overlays.open('modal', { type: 'sector', market: mkt, sector: field(identity, 'sector') as string }, { returnFocus: e.currentTarget as HTMLElement });
    }
  }

  // ── 주소의 탭으로(탭 · 옛 주소 · [봇 판단 →]) — 그 절만 그린다(`activeSection`). 탭 줄이 화면 위로 지나갔으면 그 절 머리로 올리고,
  // 근거는 펼쳐서 그 자리로. `chart` = 작업면, `overview` = 맨 위. ──
  function jump(id: SectionId) {
    if (id === 'evidence') evidOpen = true;
    onneed(id);
    tick().then(() => {
      const el = document.getElementById(sectionDomId(id === 'evidence' ? id : activeSection));
      if (!el) return;
      // 머리 + 위 고정 탭(v2) + 절 목차 밑에 절 머리가 보이게.
      const masthead = (parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--masthead-h')) || 0) + (parseFloat(getComputedStyle(el).getPropertyValue('--analysis-tabs-h')) || 0);
      const top = el.getBoundingClientRect().top;
      if (id === 'evidence' || top < masthead + 52 || top > window.innerHeight) el.scrollIntoView({ block: 'start' });
    });
  }
  let lastTab: string | null = null;
  $effect(() => {
    const t = tab;
    const key = `${market}/${symbol}/${t}`;
    if (key === lastTab) return;
    const first = lastTab === null;
    lastTab = key;
    if (isSectionId(t)) untrack(() => jump(t));
    else if (!first) window.scrollTo({ top: 0 });
  });
  /** 위 고정 탭(v2) — 주소 칸이 `chart` · `book` 이면 그 탭, 절이면 종목정보. */
  const top = $derived(analysisTop(tab));
  // 차트 탭 오른쪽 '다음 일정' = 컨센서스 본문의 일정 블록 — 차트 탭이 열려 있을 때만 그 본문을 묻는다.
  // 종목정보 한눈 요약 = 재무 · 수급 · 일정 본문 — 종목정보 탭이 열릴 때 묻는다.
  $effect(() => {
    if (!mkt || !symbol) return;
    const want: SectionNeed[] = top === 'chart' ? ['consensus'] : top === 'info' ? ['financials', 'flow', 'consensus'] : [];
    const add = want.filter((n) => !need[n]);
    if (add.length) untrack(() => (need = { ...need, ...Object.fromEntries(add.map((n) => [n, true])) }));
  });

  // ── 러너 로트의 체결 표식(v2 차트 이벤트) — 러너 사실의 로트마다 `/runtime/position` 을 차트 탭이 보일 때만, 로트 · 수량이 바뀔 때 다시. ──
  let lotEvents = $state.raw<LotEvent[]>([]);
  let lotNote = $state<string | null>(null);
  const lotKey = $derived(top === 'chart' && botData ? botData.positions.map((p) => `${p.position_id}:${p.qty}`).join(',') : '');
  $effect(() => {
    const key = lotKey;
    const ids = untrack(() => botData?.positions.map((p) => p.position_id) ?? []);
    if (!key || !ids.length) {
      lotEvents = [];
      lotNote = null;
      return;
    }
    let alive = true;
    Promise.all(ids.map((id) => requestRuntime({ kind: 'position', id }))).then((outs) => {
      if (!alive) return;
      const events: LotEvent[] = [];
      const notes: string[] = [];
      let undated = 0;
      let unknownSide = 0;
      for (const o of outs) {
        if (o.kind !== 'ready') {
          notes.push(`로트 체결을 받지 못함 — ${o.error.message}`);
          continue;
        }
        const d = (o.env as RuntimePositionEnvelope).data;
        if (!d.fills) {
          if (d.fills_blank_reason) notes.push(`로트 체결 없음 — ${d.fills_blank_reason}`);
          continue;
        }
        const got = lotCallouts(d.fills);
        events.push(...got.events);
        undated += got.undated;
        unknownSide += got.unknownSide;
      }
      if (undated) notes.push(`체결 시각이 없는 체결 ${undated}건은 표식에서 뺌`);
      if (unknownSide) notes.push(`매매 방향(BUY · SELL) 밖 체결 ${unknownSide}건은 표식에서 뺌`);
      lotEvents = events;
      lotNote = notes.length ? notes.join(' · ') : null;
    });
    return () => {
      alive = false;
    };
  });

  /** 현재가 알약 둘째 줄 — 시장 달력(`ui.market_session.v1`)의 지금 구간 끝까지 남은 시간. 장이 닫혔거나 구간을 모르면 없음. */
  const countdown = $derived.by(() => {
    const d = desk.marketSession.env?.data ?? null;
    const row = d && mkt ? sessionRow(d, mkt) : null;
    if (!row || row.status !== 'READY' || !row.state || row.state === 'CLOSED') return null;
    const t = now.ms;
    let best: number | null = null;
    for (const p of row.phases) {
      if (p.state !== row.state) continue;
      const left = msUntilLocal(p.until, row.time_zone, t);
      const started = msUntilLocal(p.from, row.time_zone, t) === null;
      if (left !== null && started && (best === null || left < best)) best = left;
    }
    return countdownText(best);
  });
  // 호가·체결 탭의 일별 투자자 수급은 수급·주주 절과 같은 본문(flow)을 쓴다 — 탭이 열리면 그 본문을 묻는다.
  $effect(() => {
    if (top === 'book' && mkt && symbol) untrack(() => onneed('ownership'));
  });
  /** 차트 작업면(전체 화면) — v2 에서 주소 `chart` 는 차트 탭이므로 작업면은 주소 없이 [크게]로 연다. 종목이 바뀌면 닫는다. */
  let bigOpen = $state(false);
  $effect(() => {
    void `${market}/${symbol}`;
    bigOpen = false;
  });
  const workspaceOpen = $derived(bigOpen && !!mkt && !!symbol);
  function closeWorkspace() {
    bigOpen = false;
  }
</script>

{#snippet infoHead()}<h3 class="sheet-h">{displayName ?? symbol}</h3>{/snippet}

{#snippet valuationPart(m: 'KR' | 'US')}
  <h3 class="sub fin-side">밸류에이션</h3>
  {#if finBody}<ValuationBlock body={finBody} market={m} />{/if}
{/snippet}

{#snippet consensusPart(m: 'KR' | 'US')}
  <!-- 컨센서스 = 밸류에이션 아래 작게(정민님 10-19) — 컨센서스의 한 곳. 리포트 절 값의 수정 추이 · 서프라이즈 표는 값이 있을 때만 이 블록
       바로 아래 한 줄 전체(열이 많아 오른쪽 칸에 들지 않는다 — consensusTables). -->
  <div class="cons-small">
    <h3 class="sub fin-side">컨센서스</h3>
    {#if consBody}
      <ConsensusBlock body={consBody} market={m} price={liveQuote?.price ?? lastBar?.close ?? null} compact />
    {:else}
      {@render bodyState(cons.state, cons.state.env?.data.content ? null : (cons.state.env?.data.blank_reason ?? null), '컨센서스', () => consReq && cons.reload(consReq))}
    {/if}
  </div>
{/snippet}

{#snippet consensusTables(m: 'KR' | 'US')}
  {#if consTables}
    <div class="cons-wide">
      {#each consTables.tables as t (t.id)}<ReportTable table={t} evidence={consTables.evidence} market={m} />{/each}
    </div>
  {/if}
{/snippet}

{#snippet partTail(reportId: string, columns: 1 | 2 = 2)}
  <!-- 합친 절의 한 부분 끝 — 그 리포트 절의 지금 값 · 리포트 줄(문장 · 근거 칩). -->
  {#if mkt}
    <SectionValues values={values.slot(mkt, symbol, reportId)} sectionId={reportId} market={mkt} liveTables={LIVE_TABLES[reportId] ?? []} {columns} echo={values.echoes(mkt, symbol, tabParts, reportId)} onretry={() => values.retryAlike(mkt, symbol, tabParts, reportId)} />
    {#if rep}<ReportLine report={rep} sectionId={reportId} market={mkt} tables={false} />{/if}
  {/if}
{/snippet}

{#snippet bodyEcho(q: { env: unknown; error: FetchError | null }, blank: string | null, first: string)}
  <!-- 같은 탭에서 같은 응답(같은 요청)의 받는 중 · 실패 · 빈 본문을 앞 구획(`first`)이 이미 보임 — 여기서는 되풀이하지 않는다(정민님 10-20). -->
  {#if q.error && !q.env}
    <p class="dim" use:tip={`${first}과 같은 응답 — ${failureText(q.error)}`}>—</p>
  {:else if q.env}
    <p class="dim" use:tip={blank ? `${first}과 같은 응답 — ${blank}` : null}>—</p>
  {:else}
    <SkLines lines={3} />
  {/if}
{/snippet}

{#snippet bodyState(q: { env: unknown; pending: boolean; since: number | null; error: FetchError | null }, blank: string | null, label: string, onretry: () => void)}
  {#if q.error && !q.env}
    <ErrorState error={q.error} pending={q.pending} {onretry} />
  {:else if q.env}
    {@const why = plainWords(blank ?? `${label} 본문 없음`, phone)}
    {#if why.raw}<div use:tip={why.raw}><Blank reason={why.text} compact /></div>{:else}<Blank reason={blank ?? `${label} 본문 없음`} compact />{/if}
  {:else}
    <SkLines lines={4} {label} since={q.since} />
  {/if}
{/snippet}

<PageFrame page="stock" tab="analysis" tabHref={(t) => tabPath('stock', t)}>
  <div class="ana">
    {#if mkt && symbol}
      <!-- 위 고정 탭(v2): 스크롤해도 머리(상단 바 · 주의 띠) 밑에 붙어 따라온다. 주소가 있는 이동이라 링크 목록(aria-current). -->
      <!-- 선택 표시 = 데스크 공용 탭(Tabs — 브리핑 서브탭과 같은 미끄러지는 밑줄, 2026-10-25 정민님 "선택표시 형식이 다르다"). -->
      <div class="atabs">
        <Tabs label="종목분석 탭" items={ANALYSIS_TABS.map((t) => ({ id: t.id, label: t.label, href: router.href(analysisPath(mkt, symbol, t.id)) }))} current={top} />
      </div>
    {/if}
    {#if market && symbol}
      <!-- 머리(정민님 10-19 시안): 이름 · ♥ · 가격 줄 · 코드·거래소 · 섹터 칩 · 업종. 봇 이야기는 오른쪽 셋업 칸과 자동매매. -->
      <header class="sym" aria-label="선택한 종목" bind:this={symEl}>
        {#if displayName}
          <h2 class="name">{displayName}</h2>
        {:else if ref === 'pending' && head.state.pending}
          <Skeleton width="180px" height="26px" />
        {:else}
          <h2 class="name missing">{symbol}</h2>
        {/if}
        {#if mkt && symbol}<InterestHeart market={mkt} {symbol} />{/if}
        <!-- 가격 한 줄(정민님 10-19, 증권사 머리처럼): 이름 옆 ● 현재가 · 등락 % · 세션 · 시각 — 한 번만. 점 = 실시간 상태, 툴팁 = 수신 · 호가 시각 · 일봉 기준. -->
        <span class="px-line">
          {#if liveQuote?.price}
            {@const pct = closedChange ? closedChange.pct : liveQuote.change_pct}
            <span class="dot {liveDot.state}" role="img" aria-label="실시간 상태 — {liveDot.text}" use:tip={liveDot.text}></span>
            <span class="px tnum" class:up={(pct ?? 0) > 0} class:down={(pct ?? 0) < 0} use:tip={'수집기 현재가 — 등락은 전일 종가 대비'}><RollText text={priceText(liveQuote.price)} dir={Math.sign(liveQuote.change_pct ?? 0)} flash /></span>
            {#if pct !== null && pct !== undefined}<span class="chg tnum" class:up={pct > 0} class:down={pct < 0} use:tip={closedChange?.why ?? null}>{signedPct(pct)}</span>{/if}
            <span class="dim tnum" use:tip={closedChange?.pct === null ? closedChange.why : null}>{sessionText}{liveQuote.price_received_at ? ` · ${kstStamp(liveQuote.price_received_at, now.minute)}` : ''}</span>
          {:else if lastBar}
            <span class="dot {liveDot.state}" role="img" aria-label="실시간 상태 — {liveDot.text}" use:tip={liveDot.text}></span>
            <span class="px tnum" class:up={(lastChange ?? 0) > 0} class:down={(lastChange ?? 0) < 0}>{priceText(lastBar.close)}</span>
            {#if lastChange !== null}<span class="chg tnum" class:up={lastChange > 0} class:down={lastChange < 0}>{signedPct(lastChange)}</span>{/if}
            <span class="dim tnum">{lastBar.date.slice(5, 10)} 종가{#if field(overviewBody?.snapshot.value ?? null, 'price_currency')} · {field(overviewBody?.snapshot.value ?? null, 'price_currency')}{/if}</span>
          {:else if headData && !headData.content && reqLine.kind === 'none'}
            <span class="dim">{headData.blank_reason ?? '분석 없음'}</span>
          {:else if head.state.pending || chart.state.pending}
            <LoadingNote label="시세·1단 분석" since={head.state.since ?? chart.state.since} />
          {/if}
        </span>
        {#if phone}
          <!-- 폰(정민님 10-26 "조밀조밀 보여줄 필요가 없을거같다"): 이름 · 큰 가격 · 한 줄 — 코드 · 거래소 · 섹터 칩 · 업종 · 종목 종류 ·
               다른 이름은 이 한 줄을 누르면 아래 시트에(섹터 칩 = 섹터 퀵을 여는 단추도 거기). -->
          <button type="button" class="info-line press" aria-haspopup="dialog" onclick={() => (infoOpen = true)}>
            <span class="mono">{symbol}</span>{#if sectorName}<span> · {sectorName.text}</span>{/if}
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 6l6 6-6 6" /></svg>
          </button>
        {:else}
        <!-- 거래소는 가격 줄(세션 · 거래소)이 이미 말할 때 한 번만(정민님 10-20 "나스닥이 두 번") — 실시간 시세가 없을 때만 여기. -->
        <span class="code mono">{symbol}{#if !sessionText && field(identity, 'corp_class')} · <Term domain="exchange" code={field(identity, 'corp_class') as string} />{/if}</span>
        {#if headData?.instrument_class && headData.instrument_class !== 'STOCK'}
          <span class="alt" use:tip={'심볼 마스터가 적은 종목 종류'}>{say('instrumentClass', headData.instrument_class, headData.instrument_class)}</span>
        {/if}
        {#if sectorName}
          <button type="button" class="chip" onclick={openSector} use:tip={sectorName.tip}>{sectorName.text}</button>
        {/if}
        {#if industryName || (ref !== 'pending' && ref && altName(ref))}
          <span class="alt">{#if industryName}<span use:tip={industryName.tip}>{industryName.text}</span>{/if}{#if industryName && ref !== 'pending' && ref && altName(ref)} · {/if}{#if ref !== 'pending' && ref && altName(ref)}{altName(ref)}{/if}</span>
        {/if}
        {/if}
        {#if ref === null && !displayName}<span class="note">{dictFailure ?? '종목 사전에 없음'}</span>{/if}
        <AnalysisRequestLine line={reqLine} busy={analysisRequest.busy} onretry={() => void analysisRequest.ask()} />
      </header>
      {#if phone}
        <Sheet open={infoOpen} onclose={() => (infoOpen = false)} label="종목 정보" head={infoHead}>
          <div class="sheet-b">
            <FactList facts={headFacts} label="종목 정보" />
            {#if sectorName}
              <button
                type="button"
                class="sheet-go press"
                onclick={(e) => {
                  infoOpen = false;
                  openSector(e);
                }}>섹터 {sectorName.text} 보기</button
              >
            {/if}
          </div>
        </Sheet>
      {/if}
    {/if}
    {#if mkt && symbol}
      {@const hs = head.state}
      {#if hs.error && !hs.env}<ErrorState error={hs.error} pending={hs.pending} onretry={() => headReq && head.reload(headReq)} />{/if}
      {#if headData && !headData.content}<Blank reason={headData.blank_reason} />{/if}
    {/if}
  {#if market && symbol && !valid}
    <Blank reason="시장 {market} — 종목분석은 국장(KR)·미장(US)만(주소의 시장 값이 러너 어휘가 아님)" />
  {:else if mkt && symbol}
    {#if top === 'chart'}
    <div class="doc">
      <div class="main">
        <div class="chart">
          <ChartPanel
            env={panel.env}
            error={panel.error}
            pending={panel.pending}
            since={panel.since}
            levels={botLevels}
            {readingLevels}
            {planZones}
            {runnerZone}
            {marks}
            {tf}
            ontf={(next) => (tf = next)}
            height={620}
            v2
            {lotEvents}
            {countdown}
            onretry={panelReload}
            onmark={openEvent}
            anchor={anchorTs}
            onanchor={(ts) => (anchor = ts === null ? null : { key: anchorKey, ts })}
            onbig={() => (bigOpen = true)}
            setupsInRail
          />
          {#if lotNote}<p class="lotnote">{lotNote}</p>{/if}
        </div>
      </div>
      <aside class="rail-col">
        <div class="rail-in">
          <AnalysisRail market={mkt} {live} bot={bot.state.env} setups={dailySetups} bars={daily?.bars ?? []} selected={selectedSetup} onpick={pickSetup} loaded={daily?.tf === 'D1'} bookHref={router.href(analysisPath(mkt, symbol, 'book'))} flow={flowNow.state.env?.data ?? null} setupBar={tf === 'D1' && !!dailySetups?.items}>
            {#snippet scenario()}
              <SummaryLines plan={planData} error={plan.error} pending={plan.pending} since={plan.since} onretry={() => plan.retry()} />
            {/snippet}
            {#snippet next()}
              {#if consBody}
                <EarningsDateBlock body={consBody} />
              {:else}
                {@render bodyState(cons.state, cons.state.env?.data.content ? null : (cons.state.env?.data.blank_reason ?? null), '일정', () => consReq && cons.reload(consReq))}
              {/if}
            {/snippet}
          </AnalysisRail>
        </div>
      </aside>
    </div>
    {:else if top === 'book'}
    <!-- 호가·체결(v2 시안 V2StockBook): 10단 호가 · 시세 / 장중 수급 · 투자자 일별 · 프로그램 — BookTab. -->
    <BookTab {live} market={mkt} flowEnv={flowNow.state.env} flowError={flowNow.state.error} flowPending={flowNow.state.pending} onflowretry={() => flowNowReq && flowNow.reload(flowNowReq)} daily={flowBody?.investor_daily ?? null} dailyBlank={flowBody?.investor_blank_reason ?? null} lastBar={lastBar} />
    {:else}
    <div class="main info">
        <!-- 하위 탭은 머리 바로 밑(정민님 10-25 "똑같은 정보가 계속 나와" — 한눈 요약이 모든 하위 탭 위에 서서 다른 탭의 블록을 되풀이했다). -->
        <SectionIndex market={mkt} {symbol} onjump={jump} head={foldedHead} watch={symEl} fund={fundClass !== null} active={activeSection} />

        <div class="sections">
          <!-- 절은 종목마다 새로(절이 한 번만 묻는다 — 같은 페이지에서 종목을 바꾸면 화면에 있던 절도 새 종목 본문을 다시 묻게). -->
          {#key `${mkt}:${symbol}`}
          <!-- 탭마다 그 절 하나만(2026-10-19 정민님) — 절은 탭이 열릴 때 그 본문을 받는다. -->
          {#if activeSection === 'summary'}
          <!-- 한눈 요약(v2 시안 V2StockInfo)은 분석 리포트 탭에만 — 각 칸은 자기 하위 탭으로 가는 줄인 요약. -->
          <InfoGlance
            market={mkt}
            fin={finBody}
            flow={flowBody}
            cons={consBody}
            judged={!!overviewBody?.metric_evaluations}
            hrefs={{ fundamentals: router.href(analysisPath(mkt, symbol, 'fundamentals')), ownership: router.href(analysisPath(mkt, symbol, 'ownership')), news: router.href(analysisPath(mkt, symbol, 'news')), book: router.href(analysisPath(mkt, symbol, 'book')) }}
          >
            {#snippet pending(label: string)}
              {@const q = label === '재무' ? fin.state : label === '일정' ? cons.state : flow.state}
              {@render bodyState(q, q.env?.data.content ? null : (q.env?.data.blank_reason ?? null), label, () => (label === '재무' ? finReq && fin.reload(finReq) : label === '일정' ? consReq && cons.reload(consReq) : flowReq && flow.reload(flowReq)))}
            {/snippet}
          </InfoGlance>
          <LazySection id="summary" {onneed} meta={refreshMark('summary')}>
            <EntryOpinion tracker={opinion} />
            <ReportStatus tracker={report} />
            {#if rep}
              <ReportCover report={rep} market={mkt} liveTables={LIVE_TABLES.cover ?? []} />
            {/if}
            <h3 class="sub">지표 판정</h3>
            <JudgeGrid body={overviewBody} pioHref={router.href(analysisPath(mkt, symbol, 'fundamentals'))} />
          </LazySection>
          {:else if activeSection === 'fundamentals'}
          <LazySection id="fundamentals" {onneed} meta={refreshMark('fundamentals')} folded={foldOf('fundamentals')}>
            <!-- 정민님 10-19: 1줄 실적 추이 | 피오트로스키 · 2줄 재무제표(약 60%) | 밸류에이션 위 · 컨센서스 아래(약 40%). 같은 숫자는 한 곳. -->
            {#if finBody}
              <FinancialsPanel body={finBody} market={mkt} elsewhere={stmtElsewhere}>
                {#snippet aside()}
                  {@render valuationPart(mkt)}
                  {@render consensusPart(mkt)}
                {/snippet}
              </FinancialsPanel>
              {@render consensusTables(mkt)}
            {:else}
              {@render bodyState(fin.state, fin.state.env?.data.content ? null : (fin.state.env?.data.blank_reason ?? null), '재무', () => finReq && fin.reload(finReq))}
              {@render consensusPart(mkt)}
              {@render consensusTables(mkt)}
            {/if}
            {@render partTail('earnings')}
            {@render partTail('statements')}
            {@render partTail('valuation')}
          </LazySection>
          {:else if activeSection === 'fund'}
            <!-- 펀드(ETF · ETP)에만 — 사업 자리에: 구성 · 직전 보고 대비 · 다른 ETF 와 겹침(§26.3). -->
            <LazySection id="fund" {onneed}>
              <FundComposition market={mkt} {symbol} env={fundView.state.env} error={fundView.state.error} pending={fundView.state.pending} since={fundView.state.since} onretry={() => fundViewReq && fundView.reload(fundViewReq)} />
            </LazySection>
          {:else if activeSection === 'business'}
            <LazySection id="business" {onneed} meta={refreshMark('business')}>
              <!-- 사업 개요 | 섹터 · 업종 줄 · 미국 리서치(정민님 10-19 "한 행에 두 가지"). 표(부문 · 고객 · 공급사)는 아래 한 줄 전체. -->
              <div class="pair biz">
              <div class="col"><BusinessFacts overview={overviewBody} financials={finBody} /></div>
              <div class="col">
              {#if relBody}
                <p class="line">
                  <span use:tip={sectorName?.tip ?? null}>{sectorName?.text ?? relBody.sector.sector ?? '섹터 없음'}</span>{#if industryName}<span use:tip={industryName.tip}> · {industryName.text}</span>{:else if relBody.sector.industry} · {relBody.sector.industry}{/if}
                  {#if relBody.sector.sector_rank !== null}<span class="dim"> · 섹터 안 시총 {relBody.sector.sector_rank} / {relBody.sector.sector_peer_count ?? '—'}{relBody.sector.rank_asof ? ` (${relBody.sector.rank_asof})` : ''}</span>{:else if relBody.sector.rank_blank_reason}<span class="dim" use:tip={relBody.sector.rank_blank_reason}> · 섹터 안 순위 없음</span>{/if}
                  <a class="more" href={router.href(analysisPath(mkt, symbol, 'sector'))}>섹터 안 자리 · 상대강도 →</a>
                </p>
              {/if}
              {#if consBody}<UsResearchBlock body={consBody} market={mkt} />{/if}
              </div>
              </div>
              {@render partTail('business')}
            </LazySection>
          {:else if activeSection === 'ownership'}
          <LazySection id="ownership" {onneed} meta={refreshMark('ownership')}>
            <h3 class="sub first">수급·시장</h3>
            <!-- 장중 수급 · 투자자 일별 · 프로그램 매매의 정본은 호가·체결 탭 하나(정민님 10-25 "똑같은 정보가 계속 나와") — 여기는 그리로 가는 한 줄. -->
            <p class="line"><a class="more" href={router.href(analysisPath(mkt, symbol, 'book'))}>장중 수급 · 투자자 일별 · 프로그램 매매 → 호가·체결</a></p>
            <SummaryPanel market={mkt} body={overviewBody} chart={daily} rows={['trend', 'position', 'flow']} source={false} />
            {#if flowBody}
              <MarketFlowBlock body={flowBody} market={mkt} funds={funds.state} onfunds={() => document.getElementById('part-shareholder')?.scrollIntoView({ block: 'start' })} />
            {:else}
              {@render bodyState(flow.state, flow.state.env?.data.content ? null : (flow.state.env?.data.blank_reason ?? null), '수급', () => flowReq && flow.reload(flowReq))}
            {/if}
            {@render partTail('market')}

            <!-- 주주 | 희석(정민님 10-19 "한 행에 두 가지") — 넓은 화면에서 나란히, 1100px 이하 위아래. -->
            <div class="pair">
            <div class="col">
            <h3 class="sub part" id="part-shareholder">주주환원·지배구조</h3>
            {#if flowBody}
              <OwnershipBlock body={flowBody} />
            {:else}
              {@render bodyEcho(flow.state, flow.state.env?.data.content ? null : (flow.state.env?.data.blank_reason ?? null), '수급')}
            {/if}
            <SectionValues values={values.slot(mkt, symbol, 'shareholder')} sectionId="shareholder" market={mkt} liveTables={LIVE_TABLES.shareholder ?? []} columns={1} echo={values.echoes(mkt, symbol, tabParts, 'shareholder')} onretry={() => values.retryAlike(mkt, symbol, tabParts, 'shareholder')} />
            <!-- 13F 기관 보유(위 절 값) 바로 아래 — 두 집계가 다르다는 한 문장으로 시작(§26.1). -->
            <FundHoldersBlock market={mkt} env={funds.state.env} error={funds.state.error} pending={funds.state.pending} since={funds.state.since} onretry={() => fundsReq && funds.reload(fundsReq)} />
            {#if rep}<ReportLine report={rep} sectionId="shareholder" market={mkt} tables={false} />{/if}
            </div>
            <div class="col">
            <h3 class="sub part">희석·오버행</h3>
            {#if partFold('dilution')}
              <p class="dim">{partFold('dilution')}</p>
            {:else}
              {#if flowBody}
                <DilutionBlock body={flowBody} />
              {:else}
                {@render bodyEcho(flow.state, flow.state.env?.data.content ? null : (flow.state.env?.data.blank_reason ?? null), '수급')}
              {/if}
              {@render partTail('dilution', 1)}
            {/if}
            </div>
            </div>
          </LazySection>
          {:else if activeSection === 'sector'}
          <!-- 섹터(정민님 10-19 — 수급·주주에서 분리): 한 줄 자리 · 러너 섹터 상대강도 막대 | 섹터 안 자리 카드 · 피어 비교(밸류에이션 절 값의 피어 표 — 한 곳). -->
          <LazySection id="sector" {onneed} meta={refreshMark('sector')}>
            <SectorPlace
              market={mkt}
              {symbol}
              place={{
                sector: relBody?.sector.sector ?? (typeof field(identity, 'sector') === 'string' ? (field(identity, 'sector') as string) : null),
                sectorName: sectorName?.text ?? null,
                industry: industryName?.text ?? relBody?.sector.industry ?? null,
                rank: relBody?.sector.sector_rank ?? null,
                of: relBody?.sector.sector_peer_count ?? null,
              }}
            />
            {@const peerSlot = values.slot(mkt, symbol, 'valuation')}
            {#if peerSlot?.status === 'ready'}
              {@const peers = peerSlot.data.tables.get('peers')}
              {#if peers}
                <ReportTable table={peers} evidence={peerSlot.data.evidence} market={mkt} />
              {:else}
                <p class="dim">피어 비교 — 서버 응답에 피어 표가 없음(형식 결함으로 화면이 뺌)</p>
              {/if}
            {:else}
              <SectionValues values={peerSlot} sectionId="valuation" market={mkt} liveTables={[]} onretry={() => values.retry(mkt, symbol, 'valuation')} />
            {/if}
          </LazySection>
          {:else if activeSection === 'news'}
          <LazySection id="news" {onneed} meta={refreshMark('news')}>
            {#if newsBody}
              <NewsBlock body={newsBody} market={mkt} {symbol} marks={overviewBody?.disclosure_marks ?? []} chartFrom={daily?.bars?.[0]?.date ?? null} />
            {:else}
              {@render bodyState(news.state, news.state.env?.data.content ? null : (news.state.env?.data.blank_reason ?? null), '공시·뉴스', () => newsReq && news.reload(newsReq))}
            {/if}
            <h3 class="sub">이벤트 달력</h3>
            {#if consBody}
              <EarningsDateBlock body={consBody} />
            {:else}
              {@render bodyState(cons.state, cons.state.env?.data.content ? null : (cons.state.env?.data.blank_reason ?? null), '일정', () => consReq && cons.reload(consReq))}
            {/if}
            {@render partTail('calendar')}
            <h3 class="sub">리스크</h3>
            {@render partTail('risks')}
          </LazySection>
          {/if}

          <!-- 근거(탭 밖 — 2026-10-19 변경 1): 탭 본문 아래 접힘 하나. 펼칠 때 그 본문을 받는다. 절마다 리포트 줄의 근거 칩은 그대로. -->
          <details class="raw evid" id={sectionDomId('evidence')} data-section="evidence" bind:open={evidOpen} ontoggle={() => evidOpen && onneed('evidence')}>
            <summary>근거 — 산출 근거 · 원천 값 · 리서치 원문 · 화면 가드가 뺀 행</summary>
            {#if evidOpen}
              {#if evidBody}
                <EvidenceBlock body={evidBody} meta={evid.state.env?.data.analysis ?? null} />
              {:else}
                {@render bodyState(evid.state, evid.state.env?.data.content ? null : (evid.state.env?.data.blank_reason ?? null), '근거', () => evidReq && evid.reload(evidReq))}
              {/if}
              {#if relBody && relBody.major_holders.value !== null}
                <details class="raw">
                  <summary>원천 값 — 주요 주주 · 지분 관계(원문)</summary>
                  <ValueView value={relBody.major_holders.value} labels={ANALYSIS_KEY_LABELS} />
                </details>
              {/if}
              <ResearchFold market={mkt} {symbol} overview={overviewBody} financials={finBody} consensus={consBody} />
            {/if}
          </details>
          {/key}
        </div>
    </div>
    {/if}
    {#if workspaceOpen}
      <ChartWorkspace
        title={`${displayName ?? symbol} ${symbol}`}
        chart={panel.env}
        chartError={panel.error}
        chartPending={panel.pending}
        chartSince={panel.since}
        {tf}
        ontf={(next) => (tf = next)}
        levels={botLevels}
        {readingLevels}
        {planZones}
        {runnerZone}
        {marks}
        onchartretry={panelReload}
        onmark={openEvent}
        onclose={closeWorkspace}
        market={mkt}
        setups={dailySetups}
        bars={daily?.bars ?? []}
        selected={selectedSetup}
        onpick={pickSetup}
      />
    {/if}
  {:else}
    <div class="choose">
      <button type="button" class="open" onclick={() => overlays.open('modal', { type: 'palette' })}>
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><circle cx="11" cy="11" r="7" /><path d="M20 20l-3.5-3.5" /></svg>
        종목 검색 <kbd>/</kbd>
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
  </div>
  {#if mkt && symbol}
    <OrderTicket market={mkt} {symbol} name={displayName} prefill={orderPrefill} instrumentIds={botData?.instrument_ids ?? []} quote={liveQuote ? { price: liveQuote.price, bid: liveQuote.bid, ask: liveQuote.ask } : null} change={liveQuote?.change_pct ?? null} />
  {/if}
</PageFrame>

<style>
  /* 머리 한 줄(정민님 10-19 시안) — 이름 쪽은 왼쪽, 가격 쪽은 오른쪽 끝(좁으면 아래 줄로). */
  .sym {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 6px 14px;
    min-width: 0;
  }

  .px-line {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 10px;
  }

  /* 실시간 상태 점 — 색만 다르다(받는 중 = live, 그 밖 = 흐림, 수집 실패 = warn). */
  .dot {
    align-self: center;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--ink3);
  }

  .dot.live {
    background: var(--live);
  }

  .dot.fail {
    background: var(--warn);
  }

  .name {
    font-size: var(--fs-20);
    line-height: 28px;
    font-weight: 700;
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

  .alt {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  /* 섹터 칩 — 면 칩(테두리 상자 아님), 누르면 섹터 퀵. */
  .chip {
    align-self: center;
    padding: 1px 9px;
    border: 0;
    border-radius: 999px;
    background: var(--s2);
    font: inherit;
    font-size: var(--fs-13);
    color: var(--ink);
    cursor: pointer;
    transition: background-color var(--dur-hover) var(--ease);
  }

  .chip:hover {
    background: var(--s3);
  }

  .chip:focus-visible {
    outline: 2px solid var(--pt);
    outline-offset: 2px;
  }

  .px {
    font-family: var(--f-mono);
    font-size: var(--fs-24);
    font-weight: 600;
    color: var(--ink);
  }

  .dim {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .note {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  /* v2 종목분석 몸통 — 고정 탭 높이를 절 목차(SectionIndex, 역시 머리 밑에 붙는다)가 이어 붙도록 넘긴다. */
  .ana {
    --analysis-tabs-h: 44px;
    display: grid;
    gap: var(--sp-16);
    min-width: 0;
  }

  /* 위 고정 탭(v2): 머리 밑에 붙어 따라온다. 구획은 아래 가는 선 하나, 고른 탭 = 잉크 600 + 2px 밑줄(PageFrame 서브탭과 같은 말). */
  .atabs {
    position: sticky;
    top: var(--masthead-h);
    z-index: 6;
    height: var(--analysis-tabs-h);
    --subtab-h: var(--analysis-tabs-h);
    background: var(--bg);
    border-bottom: 1px solid var(--line);
  }

  /* 문서(왼쪽) + 레일(오른쪽, 페이지와 함께 올라감) — D2 C안. 좁으면 레일이 차트 아래로. */
  .doc {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 300px;
    gap: 0 24px;
    align-items: start;
  }

  .main {
    display: grid;
    gap: var(--sp-16);
    min-width: 0;
  }

  /* 오른쪽 패널(셋업 → 호가 → 관리)은 페이지와 함께 올라간다(정민님 10-19 — sticky 금지). 떠 있는 것은 주문 창뿐. 구획 = 1px 세로줄. */
  .rail-col {
    min-width: 0;
    align-self: stretch;
    padding-left: 20px;
    border-left: 1px solid var(--line);
  }

  .rail-in {
    padding-top: 4px;
  }

  /* 폰: 고정 탭 44px(누르는 자리) · 머리 = 이름 · 큰 가격 · 한 줄(정민님 10-26).
     보조 글자 12px 토큰 = 이 화면 안에서만 13px(폰 최소 글자 — 공용 토큰은 그대로, 시트도 이 화면 안이라 같이 받는다). */
  @media (max-width: 760px) {
    .ana {
      --analysis-tabs-h: 44px;
      --fs-12: 13px;
      --fs-11: 13px;
    }

    .sym {
      gap: 2px 10px;
    }

    .name {
      font-size: 20px;
      line-height: 28px;
    }

    .px-line {
      flex-basis: 100%;
      gap: 2px 10px;
    }

    .px {
      font-size: 30px;
      font-weight: 700;
      line-height: 36px;
    }

    .chg {
      font-size: 17px;
    }

    .dim {
      font-size: 13px;
    }

    details.raw > summary {
      padding: 12px 0;
      font-size: 15px;
      line-height: 1.4;
    }
  }

  .info-line {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    min-height: 44px;
    padding: 0;
    border: 0;
    background: none;
    font: inherit;
    font-size: 14px;
    color: var(--ink2);
    cursor: pointer;
  }

  .info-line svg {
    color: var(--ink3);
  }

  .sheet-h {
    margin: 0;
    padding: 0 4px 4px;
    font-size: 18px;
    font-weight: 700;
    color: var(--ink);
  }

  .sheet-b {
    display: grid;
    padding: 0 16px 24px;
  }

  .sheet-go {
    min-height: 48px;
    margin-top: 16px;
    border: 0;
    border-radius: var(--r-ctl);
    background: var(--s2);
    font: inherit;
    font-size: 15px;
    font-weight: 600;
    color: var(--ink);
    cursor: pointer;
  }

  @media (max-width: 1100px) {
    .doc {
      grid-template-columns: minmax(0, 1fr);
    }

    .rail-col {
      order: 0;
      padding: 16px 0 0;
      border-left: 0;
      border-top: 1px solid var(--line);
    }
  }

  .chart {
    display: grid;
    gap: 4px;
    min-width: 0;
  }

  .lotnote {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .more {
    font-size: var(--fs-13);
    color: var(--ink2);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .more:hover {
    color: var(--ink);
  }

  .sections {
    display: grid;
    gap: var(--sp-24);
    min-width: 0;
  }

  /* 종목정보(2026-10-25 정민님 "깔끔하지만 있을 거는 다 있게") — 본문 15 · 표 14 · 보조 12 이상. 블록마다 고치지 않고 이 칸 안의
     글자 토큰만 올린다(차트 탭 · 다른 페이지는 그대로). 부분 사이 = 위 가는 선 + 여백(상자 없음). */
  .info {
    --fs-11: 12px;
    --fs-13: 14px;
    --fs-body: 15px;
    --fs-lead: 15px;
    --fs-aux: 12px;
    --fs-h2: 15px;
  }

  .sub {
    margin-top: 24px;
    padding-top: 16px;
    border-top: 1px solid var(--line);
    font-size: var(--fs-15);
    font-weight: 600;
    color: var(--ink);
  }

  /* 합친 절의 첫 부분 제목 — 절 제목 바로 아래라 위 여백 없이. 부분 사이(.part)는 스크롤 목표. */
  .sub.first {
    margin-top: 0;
    padding-top: 0;
    border-top: 0;
  }

  .sub.part {
    scroll-margin-top: calc(var(--masthead-h) + var(--analysis-tabs-h, 0px) + 52px);
  }

  /* 한 행에 두 블록(정민님 10-19) — 좁은 블록 둘을 나란히, 1100px 이하 위아래. 칸 안 블록은 위에서부터 자기 폭. */
  .pair {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 0 var(--gutter, 32px);
    align-items: start;
  }

  .pair.biz {
    grid-template-columns: minmax(0, 1.6fr) minmax(0, 1fr);
  }

  .pair > .col {
    display: grid;
    align-content: start;
    gap: 8px;
    min-width: 0;
  }

  @media (max-width: 1100px) {
    .pair,
    .pair.biz {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  /* 실적·밸류 오른쪽 칸(재무제표 옆) — 밸류에이션 위, 컨센서스 아래 작게(정민님 10-19). */
  .sub.fin-side {
    margin-top: 14px;
  }

  .cons-small {
    margin-top: 10px;
  }

  .cons-wide {
    display: grid;
    gap: 18px;
    margin-top: 18px;
    min-width: 0;
  }

  .cons-small .sub {
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  /* 밀도(정민님 10-19 "가로로 길게 꾸역꾸역 화면 채우기 금지") — 절 안의 표는 내용 폭까지만. */
  .sections :global(table) {
    width: max-content;
    max-width: 100%;
  }

  .evid {
    scroll-margin-top: calc(var(--masthead-h) + var(--analysis-tabs-h, 0px) + 52px);
  }

  .evid > summary {
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink2);
  }

  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 10px;
    margin-top: 10px;
    font-size: var(--fs-14);
    color: var(--ink);
  }

  .raw {
    border-top: 1px solid var(--line);
    padding-top: 8px;
    min-width: 0;
  }

  .raw > summary {
    cursor: pointer;
    font-size: var(--fs-13);
    color: var(--ink2);
  }

  .choose {
    display: grid;
    justify-items: start;
    gap: var(--sp-16);
    max-width: 72ch;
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
