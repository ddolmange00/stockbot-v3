/**
 * 메인 스레드 데이터 클라이언트 — Worker 가 보낸 검증된 조회 모델을 Svelte 상태로 노출한다.
 * 여기서는 값을 만들지 않는다. 받은 봉투를 그대로 두고, 화면은 그 필드만 그린다.
 */
import { untrack } from 'svelte';
import type { DiscoverEnvelope, ScreenerEnvelope, WatchlistEnvelope } from './discover';
import type { ExposeSource, ExposedItem } from './expose';
import type { RotationRequest } from './atlasRotation';
import type { AtlasIntradayEnvelope } from './atlasIntraday';
import type { AlertFeedEnvelope } from './alertFeed';
import type { FieldRequest, KnowledgeEnvelope, MarketMapEnvelope, RelationsRequest, ReportLibraryEnvelope, SectorGraphEnvelope, SectorTreeEnvelope } from './atlas';
import type { MarketContextEnvelope } from './market_context';
import type { MacroPanelEnvelope } from './macroPanel';
import type { MarketSessionEnvelope } from './marketSession';
import type {
  AutomationEnvelope,
  BriefingEnvelope,
  CalendarEnvelope,
  CandidateEnvelope,
  EventRadarEnvelope,
  SectorFlowEnvelope,
  SessionReportIndexEnvelope,
} from './briefing';
import type { DictionaryEntry, HealthEnvelope, IndexStripEnvelope, SafetyEnvelope } from './contracts';
import type { RuntimeAccountEnvelope, RuntimeAutoEnvelope, RuntimeHealthEnvelope, RuntimeRequest } from './runtime';
import type { InstrumentRequest } from './instrument';
import type { DetailRequest } from './scenarioRequest';
import type { AccountEnvelope, DataHealthEnvelope, LogTailEnvelope } from './stage6';
import { mergeLiveBars, type LiveBar, type LiveError, type LiveMessage } from './live';
import {
  mergeTopic,
  type DemandTopicId,
  type DictionaryMeta,
  type FactsOutcome,
  type FactsRequest,
  type FieldOutcome,
  type RotationOutcome,
  type FundPositioningOutcome,
  type InstrumentOutcome,
  type DetailOutcome,
  type FetchError,
  type FixtureVariant,
  type FromWorker,
  type RelationsOutcome,
  type ReportOutcome,
  type ReportRequest,
  type RuntimeOutcome,
  type SearchOutcome,
  type ToWorker,
  type TopicId,
  type TopicState,
  type WsState,
} from './protocol';

/** 사전 이름 조회 결과 — 사전을 못 받았으면(`unavailable`) "사전에 없음"과 구별해 실패로 그린다. */
export interface LookupResult {
  ref: DictionaryEntry | null;
  dictionary: 'ready' | 'unavailable';
}

const IDLE = { kind: 'idle', env: null } as const;

class DeskData {
  health = $state.raw<TopicState<HealthEnvelope>>(IDLE);
  /** T4 세션 칩 — ui.market_session.v1(거래소 달력, 셸 주제). */
  marketSession = $state.raw<TopicState<MarketSessionEnvelope>>(IDLE);
  safety = $state.raw<TopicState<SafetyEnvelope>>(IDLE);
  indexStrip = $state.raw<TopicState<IndexStripEnvelope>>(IDLE);
  dictionary = $state.raw<TopicState<DictionaryMeta>>(IDLE);
  /** §15 브리핑 주제 — 브리핑 페이지가 열려 있는 동안 갱신되고, 떠나도 마지막 값은 남는다(돌아오면 바로 그림). */
  briefing = $state.raw<TopicState<BriefingEnvelope>>(IDLE);
  sectorFlow = $state.raw<TopicState<SectorFlowEnvelope>>(IDLE);
  calendar = $state.raw<TopicState<CalendarEnvelope>>(IDLE);
  eventRadar = $state.raw<TopicState<EventRadarEnvelope>>(IDLE);
  automation = $state.raw<TopicState<AutomationEnvelope>>(IDLE);
  candidates = $state.raw<TopicState<CandidateEnvelope>>(IDLE);
  sessionReports = $state.raw<TopicState<SessionReportIndexEnvelope>>(IDLE);
  /** DAT-22 시장 맥락(브리핑 주제). */
  marketContext = $state.raw<TopicState<MarketContextEnvelope>>(IDLE);
  macroPanel = $state.raw<TopicState<MacroPanelEnvelope>>(IDLE);
  /** §16 러너 원천 — 자동매매·계좌·시스템 페이지가 열려 있는 동안 갱신(떠나도 마지막 값은 남는다). */
  runtimeAutoKr = $state.raw<TopicState<RuntimeAutoEnvelope>>(IDLE);
  runtimeAutoUs = $state.raw<TopicState<RuntimeAutoEnvelope>>(IDLE);
  runtimeAccountKr = $state.raw<TopicState<RuntimeAccountEnvelope>>(IDLE);
  runtimeAccountUs = $state.raw<TopicState<RuntimeAccountEnvelope>>(IDLE);
  runtimeSystem = $state.raw<TopicState<RuntimeHealthEnvelope>>(IDLE);
  /** §17 시장 후보 — 시장 후보 페이지가 열려 있는 동안 갱신(떠나도 마지막 값은 남는다). */
  discoverKr = $state.raw<TopicState<DiscoverEnvelope>>(IDLE);
  discoverUs = $state.raw<TopicState<DiscoverEnvelope>>(IDLE);
  watchlist = $state.raw<TopicState<WatchlistEnvelope>>(IDLE);
  screener = $state.raw<TopicState<ScreenerEnvelope>>(IDLE);
  /** §20 단계 6 — Toss 실계좌 · 시스템 데이터 · 로그 꼬리(계좌·시스템 페이지가 열려 있는 동안 갱신). */
  account = $state.raw<TopicState<AccountEnvelope>>(IDLE);
  systemData = $state.raw<TopicState<DataHealthEnvelope>>(IDLE);
  systemLogs = $state.raw<TopicState<LogTailEnvelope>>(IDLE);
  /** §21 지도·자료실 — 페이지가 열려 있는 동안 갱신(떠나도 마지막 값은 남는다). */
  atlasMapKr = $state.raw<TopicState<MarketMapEnvelope>>(IDLE);
  atlasMapUs = $state.raw<TopicState<MarketMapEnvelope>>(IDLE);
  atlasKnowledge = $state.raw<TopicState<KnowledgeEnvelope>>(IDLE);
  atlasLibrary = $state.raw<TopicState<ReportLibraryEnvelope>>(IDLE);
  atlasSectors = $state.raw<TopicState<SectorTreeEnvelope>>(IDLE);
  atlasGraphKr = $state.raw<TopicState<SectorGraphEnvelope>>(IDLE);
  atlasGraphUs = $state.raw<TopicState<SectorGraphEnvelope>>(IDLE);
  atlasIntradayKr = $state.raw<TopicState<AtlasIntradayEnvelope>>(IDLE);
  atlasIntradayUs = $state.raw<TopicState<AtlasIntradayEnvelope>>(IDLE);
  /** DESK-1018 C4 알림 센터 — 셸 주제(시장마다, 주기 조회). */
  alertFeedKr = $state.raw<TopicState<AlertFeedEnvelope>>(IDLE);
  alertFeedUs = $state.raw<TopicState<AlertFeedEnvelope>>(IDLE);
  ws = $state.raw<WsState>({
    status: 'idle',
    seq: null,
    helloMs: null,
    helloAt: null,
    lastMessageAt: null,
    reason: null,
    retryAt: null,
    downSince: null,
    gaps: 0,
    rejected: 0,
  });
  /** 실시간 보기 — 보고 있는 종목의 마지막 `live` 메시지(봉은 `liveBars` 에 누적). 다른 종목을 보면 비운다. */
  live = $state.raw<LiveMessage | null>(null);
  /** 보고 있는 종목의 받은 분봉(수집기 캐시, ts 순) — 차트가 서버 봉 위에 덧붙인다. */
  liveBars = $state.raw<LiveBar[]>([]);
  /** 서버가 거절한 실시간 요청(사유 한 줄). */
  liveError = $state.raw<LiveError | null>(null);
  /** 실시간으로 보고 있는 종목 키(`KR/005930`) — null 이면 보지 않는다. */
  liveKey = $state<string | null>(null);
  /** 개발 빌드의 `?fixtures=` 일 때만 true. 화면에 FIXTURE 배지를 띄운다. */
  fixture = $state(false);
  /** Worker 가 남긴 최근 경고(진단용, 최대 20). */
  warnings = $state.raw<string[]>([]);
}

export const desk = new DeskData();

let worker: Worker | null = null;
let nextId = 1;
let latestSearch = 0;
const searchWaiters = new Map<number, (outcome: SearchOutcome | null) => void>();
const lookupWaiters = new Map<number, (result: LookupResult) => void>();
const reportWaiters = new Map<number, (outcome: ReportOutcome) => void>();
const factsWaiters = new Map<number, (outcome: FactsOutcome) => void>();
const runtimeWaiters = new Map<number, (outcome: RuntimeOutcome) => void>();
const instrumentWaiters = new Map<number, (outcome: InstrumentOutcome) => void>();
const detailWaiters = new Map<number, (outcome: DetailOutcome) => void>();
const relationsWaiters = new Map<number, (outcome: RelationsOutcome) => void>();
const fieldWaiters = new Map<number, (outcome: FieldOutcome) => void>();
const rotationWaiters = new Map<number, (outcome: RotationOutcome) => void>();
const fundPositioningWaiters = new Map<number, (outcome: FundPositioningOutcome) => void>();

function send(message: ToWorker): void {
  worker?.postMessage(message);
}

function handle(message: FromWorker): void {
  // 주제 상태는 전송 모양(TopicWire — 봉투는 새 값일 때만)을 마지막 상태와 합친다.
  switch (message.t) {
    case 'health':
      desk.health = mergeTopic(desk.health, message.state);
      break;
    case 'marketSession':
      desk.marketSession = mergeTopic(desk.marketSession, message.state);
      break;
    case 'safety':
      desk.safety = mergeTopic(desk.safety, message.state);
      break;
    case 'indexStrip':
      desk.indexStrip = mergeTopic(desk.indexStrip, message.state);
      break;
    case 'briefing':
      desk.briefing = mergeTopic(desk.briefing, message.state);
      break;
    case 'sectorFlow':
      desk.sectorFlow = mergeTopic(desk.sectorFlow, message.state);
      break;
    case 'calendar':
      desk.calendar = mergeTopic(desk.calendar, message.state);
      break;
    case 'eventRadar':
      desk.eventRadar = mergeTopic(desk.eventRadar, message.state);
      break;
    case 'automation':
      desk.automation = mergeTopic(desk.automation, message.state);
      break;
    case 'candidates':
      desk.candidates = mergeTopic(desk.candidates, message.state);
      break;
    case 'sessionReports':
      desk.sessionReports = mergeTopic(desk.sessionReports, message.state);
      break;
    case 'marketContext':
      desk.marketContext = mergeTopic(desk.marketContext, message.state);
      break;
    case 'macroPanel':
      desk.macroPanel = mergeTopic(desk.macroPanel, message.state);
      break;
    case 'runtimeAutoKr':
      desk.runtimeAutoKr = mergeTopic(desk.runtimeAutoKr, message.state);
      break;
    case 'runtimeAutoUs':
      desk.runtimeAutoUs = mergeTopic(desk.runtimeAutoUs, message.state);
      break;
    case 'runtimeAccountKr':
      desk.runtimeAccountKr = mergeTopic(desk.runtimeAccountKr, message.state);
      break;
    case 'runtimeAccountUs':
      desk.runtimeAccountUs = mergeTopic(desk.runtimeAccountUs, message.state);
      break;
    case 'runtimeSystem':
      desk.runtimeSystem = mergeTopic(desk.runtimeSystem, message.state);
      break;
    case 'discoverKr':
      desk.discoverKr = mergeTopic(desk.discoverKr, message.state);
      break;
    case 'discoverUs':
      desk.discoverUs = mergeTopic(desk.discoverUs, message.state);
      break;
    case 'watchlist':
      desk.watchlist = mergeTopic(desk.watchlist, message.state);
      break;
    case 'screener':
      desk.screener = mergeTopic(desk.screener, message.state);
      break;
    case 'account':
      desk.account = mergeTopic(desk.account, message.state);
      break;
    case 'systemData':
      desk.systemData = mergeTopic(desk.systemData, message.state);
      break;
    case 'systemLogs':
      desk.systemLogs = mergeTopic(desk.systemLogs, message.state);
      break;
    case 'atlasMapKr':
      desk.atlasMapKr = mergeTopic(desk.atlasMapKr, message.state);
      break;
    case 'atlasMapUs':
      desk.atlasMapUs = mergeTopic(desk.atlasMapUs, message.state);
      break;
    case 'atlasKnowledge':
      desk.atlasKnowledge = mergeTopic(desk.atlasKnowledge, message.state);
      break;
    case 'atlasLibrary':
      desk.atlasLibrary = mergeTopic(desk.atlasLibrary, message.state);
      break;
    case 'atlasSectors':
      desk.atlasSectors = mergeTopic(desk.atlasSectors, message.state);
      break;
    case 'atlasGraphKr':
      desk.atlasGraphKr = mergeTopic(desk.atlasGraphKr, message.state);
      break;
    case 'atlasGraphUs':
      desk.atlasGraphUs = mergeTopic(desk.atlasGraphUs, message.state);
      break;
    case 'atlasIntradayKr':
      desk.atlasIntradayKr = mergeTopic(desk.atlasIntradayKr, message.state);
      break;
    case 'atlasIntradayUs':
      desk.atlasIntradayUs = mergeTopic(desk.atlasIntradayUs, message.state);
      break;
    case 'alertFeedKr':
      desk.alertFeedKr = mergeTopic(desk.alertFeedKr, message.state);
      break;
    case 'alertFeedUs':
      desk.alertFeedUs = mergeTopic(desk.alertFeedUs, message.state);
      break;
    case 'relations': {
      const resolve = relationsWaiters.get(message.id);
      if (resolve) {
        relationsWaiters.delete(message.id);
        resolve(message.outcome);
      }
      break;
    }
    case 'field': {
      const resolve = fieldWaiters.get(message.id);
      if (resolve) {
        fieldWaiters.delete(message.id);
        resolve(message.outcome);
      }
      break;
    }
    case 'rotation': {
      const resolve = rotationWaiters.get(message.id);
      if (resolve) {
        rotationWaiters.delete(message.id);
        resolve(message.outcome);
      }
      break;
    }
    case 'fundPositioning': {
      const resolve = fundPositioningWaiters.get(message.id);
      if (resolve) {
        fundPositioningWaiters.delete(message.id);
        resolve(message.outcome);
      }
      break;
    }
    case 'runtime': {
      const resolve = runtimeWaiters.get(message.id);
      if (resolve) {
        runtimeWaiters.delete(message.id);
        resolve(message.outcome);
      }
      break;
    }
    case 'instrument': {
      const resolve = instrumentWaiters.get(message.id);
      if (resolve) {
        instrumentWaiters.delete(message.id);
        resolve(message.outcome);
      }
      break;
    }
    case 'detail': {
      const resolve = detailWaiters.get(message.id);
      if (resolve) {
        detailWaiters.delete(message.id);
        resolve(message.outcome);
      }
      break;
    }
    case 'report': {
      const resolve = reportWaiters.get(message.id);
      if (resolve) {
        reportWaiters.delete(message.id);
        resolve(message.outcome);
      }
      break;
    }
    case 'facts': {
      const resolve = factsWaiters.get(message.id);
      if (resolve) {
        factsWaiters.delete(message.id);
        resolve(message.outcome);
      }
      break;
    }
    case 'dictionary':
      desk.dictionary = mergeTopic(desk.dictionary, message.state);
      break;
    case 'ws':
      desk.ws = message.state;
      break;
    case 'live': {
      const msg = message.msg;
      if (desk.liveKey !== `${msg.market}/${msg.symbol}`) break;
      desk.live = msg;
      desk.liveError = null;
      if (msg.bars.length) desk.liveBars = mergeLiveBars(desk.liveBars, msg.bars);
      break;
    }
    case 'liveError':
      desk.liveError = message.error;
      break;
    case 'search': {
      const resolve = searchWaiters.get(message.id);
      if (resolve) {
        searchWaiters.delete(message.id);
        resolve(message.id === latestSearch ? message.outcome : null);
      }
      break;
    }
    case 'lookup': {
      const resolve = lookupWaiters.get(message.id);
      if (resolve) {
        lookupWaiters.delete(message.id);
        resolve({ ref: message.ref, dictionary: message.dictionary });
      }
      break;
    }
    case 'log':
      if (message.level === 'error') console.error(`[desk-data] ${message.message}`);
      else console.warn(`[desk-data] ${message.message}`);
      desk.warnings = [...desk.warnings.slice(-19), message.message];
      break;
  }
}

function workerFailed(reason: string): void {
  const error: FetchError = { kind: 'worker', status: null, message: `데이터 Worker 오류 — ${reason}`, path: '', retrying: false };
  const at = Date.now();
  desk.health = { kind: 'error', env: desk.health.env, error, at, retryAt: null };
  desk.marketSession = { kind: 'error', env: desk.marketSession.env, error, at, retryAt: null };
  desk.safety = { kind: 'error', env: desk.safety.env, error, at, retryAt: null };
  desk.indexStrip = { kind: 'error', env: desk.indexStrip.env, error, at, retryAt: null };
  desk.dictionary = { kind: 'error', env: desk.dictionary.env, error, at, retryAt: null };
  desk.briefing = { kind: 'error', env: desk.briefing.env, error, at, retryAt: null };
  desk.sectorFlow = { kind: 'error', env: desk.sectorFlow.env, error, at, retryAt: null };
  desk.calendar = { kind: 'error', env: desk.calendar.env, error, at, retryAt: null };
  desk.eventRadar = { kind: 'error', env: desk.eventRadar.env, error, at, retryAt: null };
  desk.automation = { kind: 'error', env: desk.automation.env, error, at, retryAt: null };
  desk.candidates = { kind: 'error', env: desk.candidates.env, error, at, retryAt: null };
  desk.sessionReports = { kind: 'error', env: desk.sessionReports.env, error, at, retryAt: null };
  desk.marketContext = { kind: 'error', env: desk.marketContext.env, error, at, retryAt: null };
  desk.macroPanel = { kind: 'error', env: desk.macroPanel.env, error, at, retryAt: null };
  desk.runtimeAutoKr = { kind: 'error', env: desk.runtimeAutoKr.env, error, at, retryAt: null };
  desk.runtimeAutoUs = { kind: 'error', env: desk.runtimeAutoUs.env, error, at, retryAt: null };
  desk.runtimeAccountKr = { kind: 'error', env: desk.runtimeAccountKr.env, error, at, retryAt: null };
  desk.runtimeAccountUs = { kind: 'error', env: desk.runtimeAccountUs.env, error, at, retryAt: null };
  desk.runtimeSystem = { kind: 'error', env: desk.runtimeSystem.env, error, at, retryAt: null };
  desk.discoverKr = { kind: 'error', env: desk.discoverKr.env, error, at, retryAt: null };
  desk.discoverUs = { kind: 'error', env: desk.discoverUs.env, error, at, retryAt: null };
  desk.watchlist = { kind: 'error', env: desk.watchlist.env, error, at, retryAt: null };
  desk.screener = { kind: 'error', env: desk.screener.env, error, at, retryAt: null };
  desk.account = { kind: 'error', env: desk.account.env, error, at, retryAt: null };
  desk.systemData = { kind: 'error', env: desk.systemData.env, error, at, retryAt: null };
  desk.systemLogs = { kind: 'error', env: desk.systemLogs.env, error, at, retryAt: null };
  desk.atlasMapKr = { kind: 'error', env: desk.atlasMapKr.env, error, at, retryAt: null };
  desk.atlasMapUs = { kind: 'error', env: desk.atlasMapUs.env, error, at, retryAt: null };
  desk.atlasKnowledge = { kind: 'error', env: desk.atlasKnowledge.env, error, at, retryAt: null };
  desk.atlasLibrary = { kind: 'error', env: desk.atlasLibrary.env, error, at, retryAt: null };
  desk.atlasSectors = { kind: 'error', env: desk.atlasSectors.env, error, at, retryAt: null };
  desk.atlasGraphKr = { kind: 'error', env: desk.atlasGraphKr.env, error, at, retryAt: null };
  desk.atlasGraphUs = { kind: 'error', env: desk.atlasGraphUs.env, error, at, retryAt: null };
  desk.atlasIntradayKr = { kind: 'error', env: desk.atlasIntradayKr.env, error, at, retryAt: null };
  desk.atlasIntradayUs = { kind: 'error', env: desk.atlasIntradayUs.env, error, at, retryAt: null };
  desk.alertFeedKr = { kind: 'error', env: desk.alertFeedKr.env, error, at, retryAt: null };
  desk.alertFeedUs = { kind: 'error', env: desk.alertFeedUs.env, error, at, retryAt: null };
  for (const resolve of searchWaiters.values()) resolve({ kind: 'error', error });
  searchWaiters.clear();
  for (const resolve of lookupWaiters.values()) resolve({ ref: null, dictionary: 'unavailable' });
  lookupWaiters.clear();
  for (const resolve of reportWaiters.values()) resolve({ kind: 'error', error });
  reportWaiters.clear();
  for (const resolve of factsWaiters.values()) resolve({ kind: 'error', error });
  factsWaiters.clear();
  for (const resolve of runtimeWaiters.values()) resolve({ kind: 'error', error });
  runtimeWaiters.clear();
  for (const resolve of instrumentWaiters.values()) resolve({ kind: 'error', error });
  instrumentWaiters.clear();
  for (const resolve of detailWaiters.values()) resolve({ kind: 'error', error });
  detailWaiters.clear();
  for (const resolve of relationsWaiters.values()) resolve({ kind: 'error', error });
  relationsWaiters.clear();
  for (const resolve of fieldWaiters.values()) resolve({ kind: 'error', error });
  fieldWaiters.clear();
  for (const resolve of rotationWaiters.values()) resolve({ kind: 'error', error });
  rotationWaiters.clear();
  for (const resolve of fundPositioningWaiters.values()) resolve({ kind: 'error', error });
  fundPositioningWaiters.clear();
}

/**
 * 첫 프레임 전에 호출한다 — 부팅 요청이 스플래시와 병렬로 시작된다. `fixture` 는 개발 빌드에서만 null 이 아니다.
 * `fixtureDelayMs` = 개발 빌드 FIXTURE 모드에서 브리핑 주제 예제를 늦게 주는 시간(골격 → 값 전환 확인용, 그 밖에는 0).
 */
export function startData(fixture: FixtureVariant | null, fixtureDelayMs = 0): void {
  if (worker) return;
  desk.fixture = fixture !== null;
  try {
    worker = new Worker(new URL('./worker.ts', import.meta.url), { type: 'module', name: 'ddolx-desk-data' });
  } catch (e) {
    workerFailed(e instanceof Error ? e.message : String(e));
    return;
  }
  worker.addEventListener('message', (event: MessageEvent<FromWorker>) => handle(event.data));
  worker.addEventListener('error', (event: ErrorEvent) => {
    event.preventDefault();
    workerFailed(event.message || '스크립트 로드 실패');
  });
  send({ t: 'init', fixture, origin: location.origin, fixtureDelayMs });
}

/** 실시간 보기 요청 더미 — 가장 나중에 연 부품(종목분석 페이지 위에 연 퀵 드로어 등)의 종목을 본다. 닫으면 그 아래 것으로 돌아간다. */
const watchStack: { id: number; market: 'KR' | 'US'; symbol: string; days: number }[] = [];
let nextWatchId = 1;

function applyWatch(): void {
  // 부품의 `$effect` 안에서 불린다 — 여기서 읽는 상태가 그 효과의 의존이 되면 쓰기와 맞물려 끝없이 다시 돈다.
  untrack(() => {
    const top = watchStack.at(-1) ?? null;
    const key = top ? `${top.market}/${top.symbol}` : null;
    if (key !== desk.liveKey) {
      desk.live = null;
      desk.liveBars = [];
      desk.liveError = null;
    }
    desk.liveKey = key;
    send(top ? { t: 'watch', market: top.market, symbol: top.symbol, days: top.days } : { t: 'unwatch' });
  });
}

/**
 * 실시간 보기 — 이 종목을 보는 동안 수집기가 KIS 에서 받아 온다(`/ws/v1` watch). 돌려받은 함수가 보기를 끝낸다 — `$effect` 정리 함수로 쓴다.
 * 서버는 연결마다 한 종목만 본다: 가장 나중에 요청한 부품의 종목, 그것을 닫으면 그 전 요청으로. `days` = 캐시할 거래일 수(1–5).
 */
export function watchLive(market: 'KR' | 'US', symbol: string, days = 2): () => void {
  const id = nextWatchId++;
  watchStack.push({ id, market, symbol, days });
  applyWatch();
  return () => {
    const at = watchStack.findIndex((w) => w.id === id);
    if (at < 0) return;
    watchStack.splice(at, 1);
    applyWatch();
  };
}

let nextExposeOwner = 1;

/**
 * ⑩ 데스크 노출 수요(정민님 결정 2026-10-13) — 이 목록(LIST)·검색 결과(SEARCH)의 종목을 수집기가 오늘 1분봉으로 받게 알린다(`/ws/v1`
 * expose). 돌려받은 함수가 이 부품의 목록을 거둔다 — `$effect` 정리 함수로 쓴다. 판정·주문과 무관(수요 알림만).
 */
export function exposeLive(source: ExposeSource, items: readonly ExposedItem[]): () => void {
  const owner = `e${nextExposeOwner++}`;
  send({ t: 'expose', source, owner, items: [...items] });
  return () => send({ t: 'expose', source, owner, items: [] });
}

/** 수동 [다시 시도] — 백오프를 초기화하고 즉시 재요청. */
export function retryTopic(topic: TopicId): void {
  send({ t: 'refetch', topic });
}

/** 팔레트를 처음 열 때 사전을 미리 받는다. */
export function warmDictionary(): void {
  send({ t: 'warm-dictionary' });
}

/** 화면 부품별 요구(페이지 · 열린 드로어·모달) — Worker 에는 합집합을 보낸다. */
const demands = new Map<string, readonly DemandTopicId[]>();

function flushDemand(): void {
  const all = new Set<DemandTopicId>();
  for (const topics of demands.values()) for (const t of topics) all.add(t);
  send({ t: 'demand', topics: [...all] });
}

/**
 * 브리핑 주제(§15)를 쓰는 동안 요구한다. 돌려받은 함수를 부르면(부품이 사라질 때) 그 요구만 거둔다 — `$effect` 의 정리 함수로 쓴다.
 */
export function demandTopics(owner: string, topics: readonly DemandTopicId[]): () => void {
  demands.set(owner, topics);
  flushDemand();
  return () => {
    demands.delete(owner);
    flushDemand();
  };
}

function workerMissing(): FetchError {
  return { kind: 'worker', status: null, message: '데이터 Worker 없음', path: '', retrying: false };
}

/** 세션 리포트 본문 한 건(ui.session_report.v1). */
export function requestReport(req: ReportRequest): Promise<ReportOutcome> {
  if (!worker) return Promise.resolve({ kind: 'error', error: workerMissing() });
  const id = nextId++;
  return new Promise((resolve) => {
    reportWaiters.set(id, resolve);
    send({ t: 'report', id, req });
  });
}

/** §16 요청 때 읽는 러너 모델(P-02 후보 · P-03 포지션 · P-04 레인 · P-05 미진입) 한 번. */
export function requestRuntime(req: RuntimeRequest): Promise<RuntimeOutcome> {
  if (!worker) return Promise.resolve({ kind: 'error', error: workerMissing() });
  const id = nextId++;
  return new Promise((resolve) => {
    runtimeWaiters.set(id, resolve);
    send({ t: 'runtime', id, req });
  });
}

/** §19 종목분석 조회 모델(개요 탭 · 차트 · 러너 사실 · P-01) 한 번. */
export function requestInstrument(req: InstrumentRequest): Promise<InstrumentOutcome> {
  if (!worker) return Promise.resolve({ kind: 'error', error: workerMissing() });
  const id = nextId++;
  return new Promise((resolve) => {
    instrumentWaiters.set(id, resolve);
    send({ t: 'instrument', id, req });
  });
}

/** 요청형 조회 한 번 — 시나리오(`ui.scenario_request.v1`, 종목분석) · 셋업 검색(`ui.setup_screen.v1`, 시장 후보). */
export function requestDetail(req: DetailRequest): Promise<DetailOutcome> {
  if (!worker) return Promise.resolve({ kind: 'error', error: workerMissing() });
  const id = nextId++;
  return new Promise((resolve) => {
    detailWaiters.set(id, resolve);
    send({ t: 'detail', id, req });
  });
}

/** §21 관계망 한 번(한 종목 중심, depth 1|2). */
export function requestRelations(req: RelationsRequest): Promise<RelationsOutcome> {
  if (!worker) return Promise.resolve({ kind: 'error', error: workerMissing() });
  const id = nextId++;
  return new Promise((resolve) => {
    relationsWaiters.set(id, resolve);
    send({ t: 'relations', id, req });
  });
}

/** §21.1 분야 구성 한 쪽(시총 순, 서버가 자른다). */
export function requestField(req: FieldRequest): Promise<FieldOutcome> {
  if (!worker) return Promise.resolve({ kind: 'error', error: workerMissing() });
  const id = nextId++;
  return new Promise((resolve) => {
    fieldWaiters.set(id, resolve);
    send({ t: 'field', id, req });
  });
}

/** §21.3 부모 대비 상대 추세 회전 한 번(단계 들어갈 때). */
export function requestRotation(req: RotationRequest): Promise<RotationOutcome> {
  if (!worker) return Promise.resolve({ kind: 'error', error: workerMissing() });
  const id = nextId++;
  return new Promise((resolve) => {
    rotationWaiters.set(id, resolve);
    send({ t: 'rotation', id, req });
  });
}

/** §26.4 · 26.5 펀드 · ETF 분기 섹터 포지셔닝(N-PORT) 한 번 — 화면은 `fundPositioning` 가게(시장마다 한 벌)로 읽는다. */
export function requestFundPositioning(market: 'KR' | 'US'): Promise<FundPositioningOutcome> {
  if (!worker) return Promise.resolve({ kind: 'error', error: workerMissing() });
  const id = nextId++;
  return new Promise((resolve) => {
    fundPositioningWaiters.set(id, resolve);
    send({ t: 'fundPositioning', id, market });
  });
}

/** 50행 넘는 사실 목록의 나머지 한 페이지. */
export function requestFacts(req: FactsRequest): Promise<FactsOutcome> {
  if (!worker) return Promise.resolve({ kind: 'error', error: workerMissing() });
  const id = nextId++;
  return new Promise((resolve) => {
    factsWaiters.set(id, resolve);
    send({ t: 'facts', id, req });
  });
}

/** 종목 검색. 더 새 검색이 시작되면 이전 호출은 null 로 끝난다. */
export function searchSymbols(q: string, limit = 20): Promise<SearchOutcome | null> {
  const id = nextId++;
  latestSearch = id;
  for (const [pending, resolve] of searchWaiters) {
    searchWaiters.delete(pending);
    resolve(null);
  }
  if (!worker) return Promise.resolve({ kind: 'error', error: workerMissing() });
  return new Promise((resolve) => {
    searchWaiters.set(id, resolve);
    send({ t: 'search', id, q, limit });
  });
}

/** 사전에서 (시장, 코드)의 이름을 찾는다. 없는 종목이면 ref = null, 사전을 못 받았으면 dictionary = 'unavailable'. */
export function lookupSymbol(market: string, code: string): Promise<LookupResult> {
  const id = nextId++;
  if (!worker) return Promise.resolve({ ref: null, dictionary: 'unavailable' });
  return new Promise((resolve) => {
    lookupWaiters.set(id, resolve);
    send({ t: 'lookup', id, market, code });
  });
}
