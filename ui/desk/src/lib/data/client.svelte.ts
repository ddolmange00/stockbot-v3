/**
 * 메인 스레드 데이터 클라이언트 — Worker 가 보낸 검증된 조회 모델을 Svelte 상태로 노출한다.
 * 여기서는 값을 만들지 않는다. 받은 봉투를 그대로 두고, 화면은 그 필드만 그린다.
 */
import type { DiscoverEnvelope, ScreenerEnvelope, WatchlistEnvelope } from './discover';
import type { FieldRequest, KnowledgeEnvelope, MarketMapEnvelope, RelationsRequest, ReportLibraryEnvelope, SectorGraphEnvelope, SectorTreeEnvelope } from './atlas';
import type { MarketContextEnvelope } from './market_context';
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
import type { DetailRequest } from './candidateDetail';
import type { AccountEnvelope, DataHealthEnvelope, LogTailEnvelope } from './stage6';
import {
  mergeTopic,
  type DemandTopicId,
  type DictionaryMeta,
  type FactsOutcome,
  type FactsRequest,
  type FieldOutcome,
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

function send(message: ToWorker): void {
  worker?.postMessage(message);
}

function handle(message: FromWorker): void {
  // 주제 상태는 전송 모양(TopicWire — 봉투는 새 값일 때만)을 마지막 상태와 합친다.
  switch (message.t) {
    case 'health':
      desk.health = mergeTopic(desk.health, message.state);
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

/** §17.1 시장 후보 정보 카드 — 후보 근거(`ui.candidate_detail.v1`) · 요청형 시나리오(`ui.scenario_request.v1`) 한 번. */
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
