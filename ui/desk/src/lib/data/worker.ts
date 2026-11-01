/**
 * 데이터 Worker — 수신·JSON 해석·계약 검증·조건부 GET·WS 변경 알림을 메인 스레드 밖에서 처리한다.
 *
 * - 조건부 GET: 받은 `ETag` 헤더(`W/"<snapshot_id>"`)를 그대로 `If-None-Match` 로 되돌려 보내 304 면 캐시 유지.
 *   ETag 헤더가 없던 응답은 조건부로 묻지 않는다(검증자를 지어내지 않음).
 * - `/ws/v1` invalidate 를 받으면 그 주제만 재조회, seq 가 건너뛰면 전 주제 재조회.
 * - 브리핑 주제(§15)는 페이지가 요구하는 동안(`demand`)만 받는다 — 요구가 없을 때 온 invalidate 는 건너뛰고,
 *   다시 요구되면 조건부 GET 으로 재검증한다(바뀌지 않았으면 304).
 * - 주기 조회(§14): health 는 15초마다. 스트림이 5초 넘게 붙어 있지 않으면(연결 전·끊김·재연결 중) safety·index_strip 과
 *   요구 중인 브리핑 주제도 다시 붙을 때까지 15초마다.
 * - 네트워크 오류·5xx·408·429 는 지수 백오프로 자동 재시도, 404·그 밖의 4xx·계약 불일치는 재시도하지 않는다.
 * - 세션 리포트 본문·목록 값 페이지는 주제가 아니라 요청 한 번(ETag 조건부, 최근 8건 캐시).
 * - FIXTURE 모드는 개발 빌드(import.meta.env.DEV)에서만 — 운영 번들에는 예제 코드가 들어가지 않고, 네트워크 실패를
 *   예제로 대체하는 경로도 없다.
 */
import { parseAtlasIntraday } from './atlasIntraday';
import { parseAlertFeed } from './alertFeed';
import { parseLiveError, parseLiveMessage } from './live';
import { sameItems, unionOf, type ExposeSource, type ExposedItem } from './expose';
import { parseDiscover, parseRunnerRows, parseScreener, parseScreenerRows } from './discover';
import {
  fieldPath,
  parseFieldMembers,
  parseKnowledge,
  parseMarketMap,
  parseRelationshipGraph,
  parseReportLibrary,
  parseSectorTree,
  parseSectorGraph,
  relationsPath,
  type FieldRequest,
  type RelationsRequest,
} from './atlas';
import { parseRotation, rotationPath, type RotationRequest } from './atlasRotation';
import { parseNportSectorFlow, sectorFlowPath } from './nport';
import { parseMarketContext } from './market_context';
import { parseMacroPanel } from './macroPanel';
import { parseMarketDirection } from './marketDirection';
import { parseMarketSession } from './marketSession';
import { parseRuntimeAccount, parseRuntimeAuto, parseRuntimeDetail, parseRuntimeHealth, runtimePath, type RuntimeDetailEnvelope, type RuntimeRequest } from './runtime';
import { instrumentPath, isIntradayTf, parseInstrument, type InstrumentEnvelope, type InstrumentRequest } from './instrument';
import { assertResearchHistoryRequest, RESEARCH_HISTORY_SCHEMA } from './researchHistory';
import { detailPath, parseDetail, type DetailEnvelope, type DetailRequest } from './scenarioRequest';
import { parseSetupScreen } from './setups';
import { parseAccount, parseDataHealth, parseLogTail } from './stage6';
import {
  parseAutomation,
  parseBriefing,
  parseCalendar,
  parseCandidates,
  parseEventRadar,
  parseSectorFlow,
} from './briefing';
import {
  ContractError,
  parseHealth,
  parseIndexStrip,
  parseSafety,
  parseSymbolDictionary,
  parseSymbolSearch,
  parseWsMessage,
  type DictionaryEntry,
  type SymbolDictionaryEnvelope,
} from './contracts';
import {
  ALERT_FEED_POLL_MS,
  BRIEF_TOPICS,
  DEMAND_TOPICS,
  FALLBACK_POLL_MS,
  HEALTH_POLL_MS,
  MARKET_SESSION_POLL_MS,
  HEAVY_REQUEST_TIMEOUT_MS,
  ONE_SHOT_RETRIES,
  REQUEST_TIMEOUT_MS,
  SEARCH_PATH,
  STREAM_DOWN_CAUTION_MS,
  TOPICS,
  TOPIC_IDS,
  WS_PATH,
  backoffDelay,
  isRetryableStatus,
  planWsMessage,
  type BriefTopicId,
  type DemandTopicId,
  type DictionaryMeta,
  type FetchError,
  type FixtureVariant,
  type FromWorker,
  type RelationsOutcome,
  type FieldOutcome,
  type RotationOutcome,
  type FundPositioningOutcome,
  type RuntimeOutcome,
  type InstrumentOutcome,
  type DetailOutcome,
  type ToWorker,
  type TopicEnvelopes,
  type TopicId,
  type TopicWire,
  type WsState,
} from './protocol';
import { RUNTIME_TOPICS as RUNTIME_TOPIC_IDS } from './protocol';
import { RefetchGate, RUNTIME_TOPIC_GAP_MS, TOPIC_GAP_MS } from './refetchGate';
import { parseServed, type ServedInfo } from './served';

interface WorkerScope {
  postMessage(message: FromWorker): void;
  addEventListener(type: 'message', listener: (event: MessageEvent<ToWorker>) => void): void;
}

const scope = self as unknown as WorkerScope;

type Fixtures = typeof import('../fixtures/index');
type AnyEnvelope = TopicEnvelopes[TopicId];

const PARSERS: { [K in TopicId]: (raw: unknown) => TopicEnvelopes[K] } = {
  health: parseHealth,
  marketSession: parseMarketSession,
  safety: parseSafety,
  indexStrip: parseIndexStrip,
  symbolDictionary: parseSymbolDictionary,
  briefing: parseBriefing,
  sectorFlow: parseSectorFlow,
  calendar: parseCalendar,
  eventRadar: parseEventRadar,
  automation: parseAutomation,
  candidates: parseCandidates,
  marketContext: parseMarketContext,
  macroPanel: parseMacroPanel,
  marketDirection: parseMarketDirection,
  runtimeAutoKr: parseRuntimeAuto,
  runtimeAutoUs: parseRuntimeAuto,
  runtimeAccountKr: parseRuntimeAccount,
  runtimeAccountUs: parseRuntimeAccount,
  runtimeSystem: parseRuntimeHealth,
  discoverKr: parseDiscover,
  discoverUs: parseDiscover,
  screener: parseScreener,
  account: parseAccount,
  systemData: parseDataHealth,
  systemLogs: parseLogTail,
  atlasMapKr: parseMarketMap,
  atlasMapUs: parseMarketMap,
  atlasKnowledge: parseKnowledge,
  atlasLibrary: parseReportLibrary,
  atlasSectors: parseSectorTree,
  atlasGraphKr: parseSectorGraph,
  atlasGraphUs: parseSectorGraph,
  atlasIntradayKr: parseAtlasIntraday,
  atlasIntradayUs: parseAtlasIntraday,
  alertFeedKr: parseAlertFeed,
  alertFeedUs: parseAlertFeed,
};

/** 지금 페이지가 요구하는 주제(§15 브리핑 · §16 러너 원천). */
let demanded = new Set<DemandTopicId>();

function isBriefTopic(id: TopicId): id is BriefTopicId {
  return (BRIEF_TOPICS as readonly TopicId[]).includes(id);
}

function isDemandTopic(id: TopicId): id is DemandTopicId {
  return (DEMAND_TOPICS as readonly TopicId[]).includes(id);
}

/** 받아야 하는 주제인가 — 셸 주제는 늘, 사전은 받기 시작한 뒤, 브리핑·러너 주제는 요구되는 동안. */
function wanted(id: TopicId): boolean {
  if (id === 'symbolDictionary') return runtime.symbolDictionary.started;
  if (isDemandTopic(id)) return demanded.has(id);
  return true;
}

/** 사전은 부팅 예산(§11 부팅 데이터 400KB)을 지키려고 첫 사용 또는 부팅 뒤 유휴 시점에 받는다. */
const DICTIONARY_IDLE_DELAY_MS = 4_000;

interface TopicRuntime {
  env: AnyEnvelope | null;
  etag: string | null;
  ctrl: AbortController | null;
  attempt: number;
  timer: ReturnType<typeof setTimeout> | null;
  /** 요청 중에 재검증 요청이 또 오면 끝난 뒤 한 번 더 받는다. */
  again: boolean;
  receivedAt: number;
  started: boolean;
  /** 마지막 실패(성공하면 null) — 재요청 중에도 화면이 실패 문구를 지우지 않게 loading 상태에 싣는다. */
  lastError: FetchError | null;
}

let origin = '';
let fixture: FixtureVariant | null = null;
/** 개발 빌드 FIXTURE 모드 전용 — 브리핑 주제 예제를 이만큼 늦게 준다(골격 → 값 전환 확인, 그 밖에는 0). */
let fixtureDelayMs = 0;
let fixturesPromise: Promise<Fixtures> | null = null;

const runtime = Object.fromEntries(
  TOPIC_IDS.map((id) => [
    id,
    { env: null, etag: null, ctrl: null, attempt: 0, timer: null, again: false, receivedAt: 0, started: false, lastError: null },
  ]),
) as Record<TopicId, TopicRuntime>;

/** 예제 모듈은 개발 빌드에서만 번들에 들어간다(운영 빌드에서는 이 분기 전체가 사라진다). */
function loadFixtures(): Promise<Fixtures> {
  if (import.meta.env.DEV) {
    fixturesPromise ??= import('../fixtures/index');
    return fixturesPromise;
  }
  return Promise.reject(new Error('FIXTURE 모드는 개발 빌드에서만 쓴다'));
}

function errorText(e: unknown): string {
  if (e instanceof Error) return e.message;
  return String(e);
}

function log(level: 'warn' | 'error', message: string): void {
  scope.postMessage({ t: 'log', level, message });
}

// ─────────────────────────────── 사전 캐시 ───────────────────────────────

let dictionaryIndex: Map<string, DictionaryEntry[]> | null = null;
let dictionaryTimer: ReturnType<typeof setTimeout> | null = null;
const pendingLookups: Array<{ id: number; market: string; code: string }> = [];

function indexDictionary(env: SymbolDictionaryEnvelope): void {
  const map = new Map<string, DictionaryEntry[]>();
  for (const ref of env.data.rows) {
    const list = map.get(ref.code);
    if (list) list.push(ref);
    else map.set(ref.code, [ref]);
  }
  dictionaryIndex = map;
}

function resolveLookup(market: string, code: string): DictionaryEntry | null {
  const refs = dictionaryIndex?.get(code);
  if (!refs) return null;
  return refs.find((r) => r.analysis_market === market) ?? refs.find((r) => r.market === market) ?? null;
}

function flushLookups(): void {
  const dictionary = dictionaryIndex ? 'ready' : 'unavailable';
  while (pendingLookups.length > 0) {
    const q = pendingLookups.shift();
    if (!q) break;
    scope.postMessage({ t: 'lookup', id: q.id, ref: resolveLookup(q.market, q.code), dictionary });
  }
}

function warmDictionary(): void {
  if (dictionaryTimer !== null) {
    clearTimeout(dictionaryTimer);
    dictionaryTimer = null;
  }
  if (!runtime.symbolDictionary.started) void fetchTopic('symbolDictionary');
}

// ─────────────────────────────── 주제 상태 전송 ───────────────────────────────

function dictionaryMeta(env: SymbolDictionaryEnvelope): DictionaryMeta {
  return {
    count: env.data.rows.length,
    universe_count: env.data.universe_count,
    blank_reason: env.data.blank_reason,
    snapshot_id: env.snapshot_id,
    generated_at: env.generated_at,
  };
}

/** 주제 상태를 메인으로 — 봉투는 새 값(`ready`)일 때만 싣는다(받는 중·실패·304 는 상태만, TopicWire). */
function post(id: TopicId, state: TopicWire<AnyEnvelope>): void {
  if (id === 'symbolDictionary') {
    // 사전 본문은 Worker 캐시에만 두고 메인에는 요약만.
    const out: TopicWire<DictionaryMeta> = state.kind === 'ready' ? { ...state, env: dictionaryMeta(state.env as SymbolDictionaryEnvelope) } : state;
    scope.postMessage({ t: 'dictionary', state: out });
    return;
  }
  // 메시지 판별자 = 주제 id. 각 주제의 상태 타입은 PARSERS 가 보장한다.
  scope.postMessage({ t: id, state } as FromWorker);
}

/**
 * 제한 시간이 걸린 fetch(§15 — 모든 GET 10초). 넘으면 요청을 끊고 `timeout` 오류로 돌린다(본문 읽기까지 포함 — 신호가 본문
 * 스트림도 끊는다). `outer` 는 호출자가 따로 끊는 신호(검색의 새 입력 등).
 */
class RequestTimeout extends Error {
  constructor(readonly ms: number) {
    super(`제한 시간 ${ms / 1000}초 초과 — 응답 없음`);
  }
}

function timeoutError(path: string, ms: number = REQUEST_TIMEOUT_MS): Omit<FetchError, 'retrying'> {
  return { kind: 'timeout', status: null, message: new RequestTimeout(ms).message, path };
}

async function timedFetch<T>(url: string, init: RequestInit, read: (res: Response) => Promise<T>, outer?: AbortSignal, ms: number = REQUEST_TIMEOUT_MS): Promise<T> {
  const ctrl = new AbortController();
  const onOuter = () => ctrl.abort();
  if (outer) {
    if (outer.aborted) ctrl.abort();
    else outer.addEventListener('abort', onOuter, { once: true });
  }
  let timedOut = false;
  const timer = setTimeout(() => {
    timedOut = true;
    ctrl.abort();
  }, ms);
  try {
    const res = await fetch(url, { ...init, signal: ctrl.signal });
    return await read(res);
  } catch (e) {
    if (timedOut) throw new RequestTimeout(ms);
    throw e;
  } finally {
    clearTimeout(timer);
    outer?.removeEventListener('abort', onOuter);
  }
}

/** 응답 한 번을 읽은 결과(본문까지 제한 시간 안에서 읽는다). */
type Read =
  | { kind: 'not-modified' }
  | { kind: 'http'; status: number; statusText: string; snippet: string; retryAfterMs: number | null }
  | { kind: 'json'; status: number; body: unknown; etag: string | null; served: ServedInfo | null }
  | { kind: 'bad-json'; status: number; message: string };

/** `Retry-After` 초(정수)만 읽는다(날짜 형식은 쓰지 않음). */
function retryAfterMs(res: Response): number | null {
  const v = res.headers.get('Retry-After');
  if (v === null || !/^\d+$/.test(v.trim())) return null;
  return Number(v.trim()) * 1000;
}

async function readResponse(res: Response): Promise<Read> {
  if (res.status === 304) return { kind: 'not-modified' };
  if (!res.ok) return { kind: 'http', status: res.status, statusText: res.statusText, snippet: await bodySnippet(res), retryAfterMs: retryAfterMs(res) };
  try {
    return { kind: 'json', status: res.status, body: await res.json(), etag: res.headers.get('ETag'), served: parseServed(res.headers) };
  } catch (e) {
    if (e instanceof DOMException && e.name === 'AbortError') throw e;
    return { kind: 'bad-json', status: res.status, message: `JSON 해석 실패 — ${errorText(e)}` };
  }
}

function clearTimer(r: TopicRuntime): void {
  if (r.timer !== null) {
    clearTimeout(r.timer);
    r.timer = null;
  }
}

function failRetry(id: TopicId, error: Omit<FetchError, 'retrying'>): void {
  const r = runtime[id];
  r.attempt += 1;
  const delay = backoffDelay(r.attempt);
  clearTimer(r);
  r.timer = setTimeout(() => {
    r.timer = null;
    // 그 사이 페이지를 떠났으면(요구 끝) 다시 묻지 않는다 — 다시 요구될 때 받는다.
    if (wanted(id)) void fetchTopic(id);
  }, delay);
  r.lastError = { ...error, retrying: true };
  post(id, { kind: 'error', error: r.lastError, at: Date.now(), retryAt: Date.now() + delay });
}

function failFinal(id: TopicId, error: Omit<FetchError, 'retrying'>): void {
  const r = runtime[id];
  clearTimer(r);
  r.lastError = { ...error, retrying: false };
  post(id, { kind: 'error', error: r.lastError, at: Date.now(), retryAt: null });
}

/** 오류 응답 본문 요약 — JSON 이면 error/message/detail 필드, HTML 이면 <title>, 그 밖은 앞 120자. */
async function bodySnippet(res: Response): Promise<string> {
  let text: string;
  try {
    text = await res.text();
  } catch {
    return '';
  }
  const trimmed = text.trim();
  if (!trimmed) return '';
  if (trimmed.startsWith('<')) {
    const title = /<title[^>]*>([^<]*)<\/title>/i.exec(trimmed)?.[1]?.trim();
    return title ? `HTML 응답 "${title}"` : 'HTML 응답';
  }
  if (trimmed.startsWith('{')) {
    try {
      const o = JSON.parse(trimmed) as Record<string, unknown>;
      for (const k of ['error', 'message', 'detail']) {
        if (typeof o[k] === 'string') return (o[k] as string).slice(0, 120);
      }
    } catch {
      // JSON 이 아니면 아래에서 원문 앞부분을 쓴다.
    }
  }
  return trimmed.replace(/\s+/g, ' ').slice(0, 120);
}

function accept(id: TopicId, env: AnyEnvelope, etag: string | null): void {
  const r = runtime[id];
  r.env = env;
  r.etag = etag;
  r.attempt = 0;
  r.lastError = null;
  r.receivedAt = Date.now();
  if (id === 'symbolDictionary') {
    indexDictionary(env as SymbolDictionaryEnvelope);
    flushLookups();
  }
  post(id, { kind: 'ready', env, receivedAt: r.receivedAt, checkedAt: r.receivedAt });
}

async function fetchTopic(id: TopicId): Promise<void> {
  const r = runtime[id];
  if (r.ctrl) {
    r.again = true;
    return;
  }
  r.started = true;
  clearTimer(r);
  const ctrl = new AbortController();
  r.ctrl = ctrl;
  const path = TOPICS[id].path;
  post(id, { kind: 'loading', since: Date.now(), lastError: r.lastError });
  try {
    if (fixture !== null) {
      if (fixtureDelayMs > 0 && isBriefTopic(id)) await new Promise((resolve) => setTimeout(resolve, fixtureDelayMs));
      const golden = (await loadFixtures()).fixtureTopic(fixture, id);
      if (golden === null) {
        failFinal(id, { kind: 'not_found', status: null, message: `${FIXTURE_NO_GOLDEN} — 이 주제의 생산자 골든은 now_a 뿐(현재 변형 ${fixture})`, path });
        return;
      }
      const env = PARSERS[id](structuredClone(golden));
      accept(id, env, null);
      return;
    }
    const headers: Record<string, string> = { Accept: 'application/json' };
    if (r.etag !== null && r.env !== null) headers['If-None-Match'] = r.etag;
    const got = await timedFetch(origin + path, { headers, cache: 'no-store', credentials: 'same-origin' }, readResponse, ctrl.signal);
    if (got.kind === 'not-modified') {
      if (r.env === null) {
        // 가진 값 없이 304 — 조건부 헤더를 보내지 않았으니 서버 계약 위반. 재시도한다.
        failRetry(id, { kind: 'http', status: 304, message: '가진 값 없이 304 응답', path });
        return;
      }
      r.attempt = 0;
      r.lastError = null;
      post(id, { kind: 'fresh', checkedAt: Date.now() });
      return;
    }
    if (got.kind === 'http') {
      if (got.status === 404) {
        failFinal(id, { kind: 'not_found', status: 404, message: `경로 없음${got.snippet ? ` · ${got.snippet}` : ''}`, path });
        return;
      }
      const error = { kind: 'http' as const, status: got.status, message: got.snippet || got.statusText || '서버 오류', path };
      if (isRetryableStatus(got.status)) failRetry(id, error);
      else failFinal(id, error);
      return;
    }
    if (got.kind === 'bad-json') {
      failRetry(id, { kind: 'parse', status: got.status, message: got.message, path });
      return;
    }
    const env = PARSERS[id](got.body);
    accept(id, env, got.etag);
  } catch (e) {
    if (e instanceof RequestTimeout) {
      failRetry(id, timeoutError(path));
    } else if (ctrl.signal.aborted) {
      return;
    } else if (e instanceof ContractError) {
      failFinal(id, { kind: 'contract', status: null, message: `계약 불일치 — ${e.message}`, path });
    } else {
      failRetry(id, { kind: 'network', status: null, message: `네트워크 오류 — ${errorText(e)}`, path });
    }
  } finally {
    if (r.ctrl === ctrl) r.ctrl = null;
    // 사전을 못 받았으면 기다리던 이름 조회에 "사전 없음"으로 답한다(재시도가 성공하면 메인이 다시 묻는다).
    if (id === 'symbolDictionary' && !dictionaryIndex) flushLookups();
    if (r.again) {
      r.again = false;
      void fetchTopic(id);
    }
  }
}

// ─────────────────────────────── /ws/v1 ───────────────────────────────

let socket: WebSocket | null = null;
let wsAttempt = 0;
let wsStartedAt = 0;
const ws: WsState = {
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
};

function postWs(patch: Partial<WsState>): void {
  Object.assign(ws, patch);
  scope.postMessage({ t: 'ws', state: { ...ws } });
}

function scheduleReconnect(reason: string): void {
  wsAttempt += 1;
  const delay = backoffDelay(wsAttempt);
  postWs({ status: 'closed', reason, retryAt: Date.now() + delay, seq: null, downSince: ws.downSince ?? Date.now() });
  setTimeout(connect, delay);
}

/** invalidate 재조회 최소 간격(`refetchGate.ts`) — 러너 주제 5초 · 그 밖 2초, 사이에 온 invalidate 는 하나로 모은다. */
const refetchGate = new RefetchGate<TopicId>((id) => ((RUNTIME_TOPIC_IDS as readonly string[]).includes(id) ? RUNTIME_TOPIC_GAP_MS : TOPIC_GAP_MS));

function refetchAll(): void {
  // 사전은 이미 받기 시작한 경우에만(부팅 예산), 브리핑 주제는 요구되는 동안만 재검증한다.
  for (const id of TOPIC_IDS) {
    if (!wanted(id)) continue;
    refetchGate.started(id);
    void fetchTopic(id);
  }
}

/** 실시간 보기로 보고 있는 종목(없으면 null) — 연결(hello)마다 다시 보낸다. */
let watching: { market: 'KR' | 'US'; symbol: string; days: number } | null = null;

/** ⑩ 출처별 부품 목록(등록 순서)과 마지막으로 보낸 합집합 — 새 연결이면 다시 보낸다(서버는 연결마다 센다). */
const exposures: Record<ExposeSource, Map<string, ExposedItem[]>> = { LIST: new Map(), SEARCH: new Map() };
const exposedSent: Record<ExposeSource, ExposedItem[] | null> = { LIST: null, SEARCH: null };
/** 보내기 사이 최소 간격(ms) — 서버는 연결마다 노출 알림을 1분에 30번까지 받는다(두 출처를 한 번에 보내면 2번). */
const EXPOSE_MIN_GAP_MS = 4_000;
const EXPOSE_SETTLE_MS = 1_500;
let exposeTimer: ReturnType<typeof setTimeout> | null = null;
let exposedAt = 0;

function sendExpose(): void {
  if (!socket || socket.readyState !== WebSocket.OPEN) return;
  for (const source of ['LIST', 'SEARCH'] as const) {
    const items = unionOf(exposures[source], source);
    if (sameItems(exposedSent[source], items) || (exposedSent[source] === null && items.length === 0)) continue;
    socket.send(JSON.stringify({ type: 'expose', source, items }));
    exposedSent[source] = items;
  }
  exposedAt = Date.now();
}

/** 목록이 바뀌면 잠시 모았다가 보낸다(검색은 글자마다 바뀐다). */
function scheduleExpose(): void {
  if (exposeTimer !== null) return;
  const wait = Math.max(EXPOSE_SETTLE_MS, EXPOSE_MIN_GAP_MS - (Date.now() - exposedAt));
  exposeTimer = setTimeout(() => {
    exposeTimer = null;
    sendExpose();
  }, wait);
}

function sendWatch(): void {
  if (!socket || socket.readyState !== WebSocket.OPEN) return;
  socket.send(JSON.stringify(watching ? { type: 'watch', ...watching } : { type: 'unwatch' }));
}

/** `live` · `live_error` 메시지면 처리하고 true(무효화 메시지와 섞지 않는다 — seq 가 없다). */
function onLiveMessage(raw: unknown): boolean {
  if (typeof raw !== 'object' || raw === null) return false;
  const type = (raw as { type?: unknown }).type;
  if (type === 'live') {
    try {
      const msg = parseLiveMessage(raw);
      if (watching && msg.market === watching.market && msg.symbol === watching.symbol) scope.postMessage({ t: 'live', msg });
    } catch (e) {
      postWs({ rejected: ws.rejected + 1 });
      log('warn', `WS: 계약에 맞지 않는 실시간 메시지를 버림 — ${errorText(e)}`);
    }
    return true;
  }
  if (type === 'live_error') {
    try {
      scope.postMessage({ t: 'liveError', error: parseLiveError(raw) });
    } catch (e) {
      log('warn', `WS: 실시간 오류 메시지 해석 실패 — ${errorText(e)}`);
    }
    return true;
  }
  return false;
}

function onSocketMessage(data: unknown): void {
  const now = Date.now();
  if (typeof data !== 'string') {
    postWs({ rejected: ws.rejected + 1, lastMessageAt: now });
    log('warn', 'WS: 문자열이 아닌 메시지를 버림');
    return;
  }
  let msg: ReturnType<typeof parseWsMessage>;
  try {
    const raw: unknown = JSON.parse(data);
    if (onLiveMessage(raw)) return;
    msg = parseWsMessage(raw);
  } catch (e) {
    postWs({ rejected: ws.rejected + 1, lastMessageAt: now });
    log('warn', `WS: 계약에 맞지 않는 메시지를 버림 — ${errorText(e)}`);
    return;
  }
  const plan = planWsMessage(ws.seq, msg, (topic) => runtime[topic].env?.snapshot_id ?? null);
  if (msg.type === 'hello') {
    wsAttempt = 0;
    // 새 연결 — 보고 있던 종목과 노출 목록을 다시 알린다(서버는 연결마다 따로 센다).
    if (watching) sendWatch();
    exposedSent.LIST = null;
    exposedSent.SEARCH = null;
    sendExpose();
    postWs({
      seq: plan.seq,
      helloMs: Math.round(performance.now() - wsStartedAt),
      helloAt: now,
      lastMessageAt: now,
      reason: null,
      downSince: null,
    });
  } else {
    const gap = plan.refetch === 'all' && plan.reason === 'gap';
    postWs({ seq: plan.seq, lastMessageAt: now, gaps: gap ? ws.gaps + 1 : ws.gaps });
  }
  if (plan.refetch === 'all') {
    if (plan.reason === 'unknown-topic' && msg.type === 'invalidate') {
      log('warn', `WS: 모르는 topic "${msg.topic}" — 전 주제 재조회`);
    }
    refetchAll();
  } else if (plan.refetch === 'one') {
    // 요구되지 않는 주제는 건너뛴다 — 다시 요구될 때 조건부 GET 으로 재검증한다.
    if (!wanted(plan.topic)) return;
    const topic = plan.topic;
    refetchGate.request(topic, () => {
      if (wanted(topic)) void fetchTopic(topic);
    });
  }
}

function connect(): void {
  if (fixture !== null) {
    postWs({ status: 'disabled', reason: 'FIXTURE 모드 — 스트림에 연결하지 않음', downSince: null });
    return;
  }
  const url = `${origin.replace(/^http/, 'ws')}${WS_PATH}`;
  wsStartedAt = performance.now();
  postWs({ status: 'connecting', retryAt: null, downSince: ws.downSince ?? Date.now() });
  let sock: WebSocket;
  try {
    sock = new WebSocket(url);
  } catch (e) {
    scheduleReconnect(`연결 생성 실패 — ${errorText(e)}`);
    return;
  }
  socket = sock;
  sock.onopen = () => {
    // hello 를 받기 전까지는 아직 붙지 않은 것으로 본다(downSince 유지).
    if (socket === sock) postWs({ status: 'open', reason: null });
  };
  sock.onmessage = (ev: MessageEvent) => {
    if (socket === sock) onSocketMessage(ev.data);
  };
  sock.onclose = (ev: CloseEvent) => {
    if (socket !== sock) return;
    socket = null;
    scheduleReconnect(`연결 종료 · code ${ev.code}${ev.reason ? ` · ${ev.reason}` : ''}`);
  };
}

// ─────────────────────────────── 주기 조회 ───────────────────────────────

function startPolling(): void {
  // health 는 WS 주제가 아니다 — 임포터 정지는 health 조회 시점에 판정되므로 스트림이 조용해도 잡힌다.
  setInterval(() => void fetchTopic('health'), HEALTH_POLL_MS);
  // 세션은 시각에 따라 바뀌는 계산값이라 WS 변경 알림이 없다 — 주기 조회(바뀌지 않았으면 304).
  setInterval(() => void fetchTopic('marketSession'), MARKET_SESSION_POLL_MS);
  // 알림 센터는 요청 때 계산하는 러너 모델이라 WS 변경 알림이 없다 — 두 시장을 주기 조회(바뀌지 않았으면 304).
  setInterval(() => {
    void fetchTopic('alertFeedKr');
    void fetchTopic('alertFeedUs');
  }, ALERT_FEED_POLL_MS);
  // 스트림이 붙어 있지 않으면 변경 알림을 못 받는다 — 다시 붙을 때까지 셸 값과 열린 페이지의 주제를 직접 다시 묻는다.
  setInterval(() => {
    if (ws.downSince === null || Date.now() - ws.downSince < STREAM_DOWN_CAUTION_MS) return;
    void fetchTopic('safety');
    void fetchTopic('indexStrip');
    for (const id of demanded) void fetchTopic(id);
  }, FALLBACK_POLL_MS);
}

// ─────────────────────────────── 한 번 조회(주제가 아닌 요청) ───────────────────────────────

type OneShot<T> = { kind: 'ready'; value: T; etag: string | null; served: ServedInfo | null } | { kind: 'error'; error: FetchError } | { kind: 'not-modified' };

/** 요청 한 번(주제가 아닌 조회) — 재시도 규칙은 `fetchOnce`(연결 실패·5xx 만 짧게), 나머지는 화면의 [다시 시도]. */
/** 503 + `Retry-After`(리포트 파일을 지금 읽을 수 없음 — 경합, §15)는 그 시간만큼 기다려 다시 묻는다(짧은 대기만, 최대 2번). */
const BUSY_RETRIES = 2;
const BUSY_WAIT_MAX_MS = 5_000;

/**
 * 한 번 조회 — 연결 실패·5xx·408·429 는 `ONE_SHOT_RETRIES` 번까지 지수 백오프로 다시 묻는다(메인 스레드 `http.ts` 와 같은 규칙).
 * 제한 시간 초과·404·그 밖 4xx·계약 불일치는 그대로 돌려준다(화면의 [다시]).
 */
async function fetchOnce<T>(path: string, parse: (raw: unknown) => T, etag: string | null, ms: number = REQUEST_TIMEOUT_MS): Promise<OneShot<T>> {
  let got = await fetchOnceRaw(path, parse, etag, ms);
  for (let attempt = 1; attempt <= ONE_SHOT_RETRIES && got.kind === 'error' && oneShotRetryable(got.error); attempt++) {
    await new Promise((resolve) => setTimeout(resolve, backoffDelay(attempt)));
    got = await fetchOnceRaw(path, parse, etag, ms);
  }
  return got;
}

function oneShotRetryable(error: FetchError): boolean {
  return error.kind === 'network' || (error.kind === 'http' && error.status !== null && isRetryableStatus(error.status));
}

async function fetchOnceRaw<T>(path: string, parse: (raw: unknown) => T, etag: string | null, ms: number = REQUEST_TIMEOUT_MS): Promise<OneShot<T>> {
  const fail = (error: Omit<FetchError, 'retrying'>): OneShot<T> => ({ kind: 'error', error: { ...error, retrying: false } });
  try {
    const headers: Record<string, string> = { Accept: 'application/json' };
    if (etag !== null) headers['If-None-Match'] = etag;
    let got = await timedFetch(origin + path, { headers, cache: 'no-store', credentials: 'same-origin' }, readResponse, undefined, ms);
    for (let i = 0; i < BUSY_RETRIES && got.kind === 'http' && got.status === 503 && got.retryAfterMs !== null && got.retryAfterMs <= BUSY_WAIT_MAX_MS; i++) {
      await new Promise((resolve) => setTimeout(resolve, got.kind === 'http' ? (got.retryAfterMs ?? 0) : 0));
      got = await timedFetch(origin + path, { headers, cache: 'no-store', credentials: 'same-origin' }, readResponse, undefined, ms);
    }
    if (got.kind === 'not-modified') {
      return etag !== null ? { kind: 'not-modified' } : fail({ kind: 'http', status: 304, message: '가진 값 없이 304 응답', path });
    }
    if (got.kind === 'http') {
      return fail({
        kind: got.status === 404 ? 'not_found' : 'http',
        status: got.status,
        message: got.status === 404 ? `경로 없음${got.snippet ? ` · ${got.snippet}` : ''}` : got.snippet || got.statusText || '서버 오류',
        path,
      });
    }
    if (got.kind === 'bad-json') return fail({ kind: 'parse', status: got.status, message: got.message, path });
    return { kind: 'ready', value: parse(got.body), etag: got.etag, served: got.served };
  } catch (e) {
    if (e instanceof RequestTimeout) return fail(timeoutError(path, e.ms));
    if (e instanceof ContractError) return fail({ kind: 'contract', status: null, message: `계약 불일치 — ${e.message}`, path });
    return fail({ kind: 'network', status: null, message: `네트워크 오류 — ${errorText(e)}`, path });
  }
}

const FIXTURE_NO_GOLDEN = 'FIXTURE 골든 없음';

/** §16 요청 때 읽는 러너 모델(P-02·03·04·05) — 주제가 아니라 한 번 조회(재시도는 화면의 [다시 시도]). */
async function runtimeDetail(id: number, req: RuntimeRequest): Promise<void> {
  const path = runtimePath(req);
  const reply = (outcome: RuntimeOutcome) => scope.postMessage({ t: 'runtime', id, outcome });
  const parse = (raw: unknown) => parseRuntimeDetail(req.kind, raw);
  if (fixture !== null) {
    const variant = fixture;
    const f = await loadFixtures();
    const golden = f.fixtureRuntime(variant, req);
    if (golden === null) {
      reply({ kind: 'error', error: { kind: 'not_found', status: null, message: `${FIXTURE_NO_GOLDEN} — ${f.FIXTURE_RUNTIME_SCOPE}`, path, retrying: false } });
      return;
    }
    try {
      reply({ kind: 'ready', env: parse(structuredClone(golden)) });
    } catch (e) {
      const message = e instanceof ContractError ? `계약 불일치 — ${e.message}` : errorText(e);
      reply({ kind: 'error', error: { kind: 'contract', status: null, message, path, retrying: false } });
    }
    return;
  }
  if (req.kind === 'aiSelection') {
    await ledgerPages(path, parse, reply);
    return;
  }
  const got = await fetchOnce(path, parse, null);
  if (got.kind === 'ready') reply(got.served ? { kind: 'ready', env: got.value, served: got.served } : { kind: 'ready', env: got.value });
  else if (got.kind === 'error') reply({ kind: 'error', error: got.error });
}

/**
 * 후보 장부(`ui.ai_selection.v1`)는 쪽으로 온다(미장 장부 + 검색식만 걸린 행이 1MB 봉투를 넘는다): 첫 쪽 뒤 `next_offset` 이 없을 때까지
 * 같은 `snapshot` 의 다음 쪽을 받아 행을 이어 붙인 한 봉투를 준다. 다른 계산의 쪽이 오면 첫 쪽부터 다시, 쪽 하나라도 못 받으면 오류 —
 * 잘린 장부를 전부처럼 보이지 않는다(셋업 검색 쪽과 같은 규칙).
 */
async function ledgerPages(path: string, parse: (raw: unknown) => RuntimeDetailEnvelope, reply: (outcome: RuntimeOutcome) => void): Promise<void> {
  type Paged = { data: { rows: unknown[]; page: PagedPage | null } };
  for (let attempt = 0; attempt <= PAGED_RESTARTS; attempt++) {
    const first = await fetchOnce(path, parse, null);
    if (first.kind === 'error') {
      reply({ kind: 'error', error: first.error });
      return;
    }
    if (first.kind !== 'ready') continue;
    const head = first.value as unknown as Paged;
    const rows = [...head.data.rows];
    let page = head.data.page;
    let moved = false;
    while (page && page.next_offset !== null) {
      const got = await fetchOnce(`${path}&offset=${page.next_offset}&snapshot=${encodeURIComponent(page.snapshot)}`, parse, null);
      if (got.kind === 'error') {
        reply({ kind: 'error', error: got.error });
        return;
      }
      const gp = got.kind === 'ready' ? (got.value as unknown as Paged).data.page : null;
      if (got.kind !== 'ready' || !gp || gp.snapshot !== page.snapshot || gp.offset !== page.next_offset) {
        moved = true;
        break;
      }
      rows.push(...(got.value as unknown as Paged).data.rows);
      page = gp;
    }
    if (moved) continue;
    const env = { ...first.value, data: { ...(first.value.data as object), rows, page: page ? { ...page, offset: 0, count: rows.length } : null } } as unknown as RuntimeDetailEnvelope;
    reply(first.served ? { kind: 'ready', env, served: first.served } : { kind: 'ready', env });
    return;
  }
  reply({ kind: 'error', error: { kind: 'network', status: null, message: '후보 장부를 이어 받는 사이 서버가 다시 계산함 — 다시 시도', path, retrying: false } });
}

/** §19 종목분석 — 주소 → 마지막 봉투와 ETag(최근 24건). 같은 종목·탭을 다시 열면 대부분 304. */
const INSTRUMENT_CACHE_LIMIT = 24;
const instrumentCache = new Map<string, { env: InstrumentEnvelope; etag: string | null }>();

/** §19 종목분석 조회 모델 — 주제가 아니라 요청 때 한 번(재시도는 화면의 [다시 시도]). */
async function instrument(id: number, req: InstrumentRequest): Promise<void> {
  const path = instrumentPath(req);
  const reply = (outcome: InstrumentOutcome) => scope.postMessage({ t: 'instrument', id, outcome });
  const parse = (raw: unknown) => {
    const env = parseInstrument(req.kind, raw);
    if (req.kind === 'researchHistory' && env.schema === RESEARCH_HISTORY_SCHEMA) assertResearchHistoryRequest(env, req);
    return env;
  };
  if (fixture !== null) {
    const variant = fixture;
    const f = await loadFixtures();
    const golden = f.fixtureInstrument(variant, req);
    if (golden === null) {
      reply({ kind: 'error', error: { kind: 'not_found', status: null, message: `${FIXTURE_NO_GOLDEN} — ${f.FIXTURE_INSTRUMENT_SCOPE}`, path, retrying: false } });
      return;
    }
    try {
      reply({ kind: 'ready', env: parse(structuredClone(golden)) });
    } catch (e) {
      const message = e instanceof ContractError ? `계약 불일치 — ${e.message}` : errorText(e);
      reply({ kind: 'error', error: { kind: 'contract', status: null, message, path, retrying: false } });
    }
    return;
  }
  const cached = instrumentCache.get(path) ?? null;
  // 분봉 차트는 서버가 처음 묶을 때 9–16초(KR M5 005930 16.5초, 데운 뒤 0.4초 — 10-27 실측) — 셋업 검색과 같은 20초.
  const heavy = req.kind === 'chart' && req.tf !== undefined && isIntradayTf(req.tf);
  const got = await fetchOnce(path, parse, cached?.etag ?? null, heavy ? HEAVY_REQUEST_TIMEOUT_MS : REQUEST_TIMEOUT_MS);
  if (got.kind === 'error') {
    reply({ kind: 'error', error: got.error });
    return;
  }
  const entry = got.kind === 'ready' ? { env: got.value, etag: got.etag } : cached;
  if (!entry) {
    reply({ kind: 'error', error: { kind: 'http', status: 304, message: '캐시 없이 304 응답', path, retrying: false } });
    return;
  }
  instrumentCache.delete(path);
  instrumentCache.set(path, entry);
  while (instrumentCache.size > INSTRUMENT_CACHE_LIMIT) instrumentCache.delete(instrumentCache.keys().next().value as string);
  reply({ kind: 'ready', env: entry.env });
}

/** 요청형 조회(시나리오 · 셋업 검색) — 주소 → 마지막 봉투와 ETag(최근 24건). 같은 종목을 다시 고르면 대부분 304. */
const detailCache = new Map<string, { env: DetailEnvelope; etag: string | null }>();

/** 요청형 시나리오 · 셋업 검색 — 요청 때 한 번(재시도는 화면의 [다시 시도]). FIXTURE 모드에는 시나리오 골든이 없다. */
async function detail(id: number, req: DetailRequest): Promise<void> {
  const path = detailPath(req);
  const reply = (outcome: DetailOutcome) => scope.postMessage({ t: 'detail', id, outcome });
  if (fixture !== null) {
    // 셋업 검색은 손으로 쓴 견본이 있다(STR-31 §6 — Rust 표면 전). 요청형 시나리오는 실서버 전용.
    const golden = req.kind === 'setups' ? (await loadFixtures()).fixtureSetups(fixture, req) : null;
    if (golden === null) {
      reply({ kind: 'error', error: { kind: 'not_found', status: null, message: `${FIXTURE_NO_GOLDEN} — 요청형 시나리오는 실서버 전용`, path, retrying: false } });
      return;
    }
    try {
      reply({ kind: 'ready', env: parseDetail(req.kind, structuredClone(golden)) });
    } catch (e) {
      const message = e instanceof ContractError ? `계약 불일치 — ${e.message}` : errorText(e);
      reply({ kind: 'error', error: { kind: 'contract', status: null, message, path, retrying: false } });
    }
    return;
  }
  const cached = detailCache.get(path) ?? null;
  if (req.kind === 'setups') {
    await pagedDetail(path, parseSetupScreen, cached, reply);
    return;
  }
  if (req.kind === 'screenerRows') {
    await pagedDetail(path, parseScreenerRows, cached, reply);
    return;
  }
  if (req.kind === 'runnerRows') {
    await pagedDetail(path, parseRunnerRows, cached, reply);
    return;
  }
  // 셋업 검색은 서버가 요청 때 레이크 스캔 표를 읽어 계산한다(세대가 바뀐 첫 읽기 · 조회 풀이 붐빌 때 10초 가까이 — 2026-10-26 05:39
  // 미장 9.95초 읽기 + 1MB 본문으로 10초 제한에 걸려 '응답 없음'). 무거운 조회 제한 시간을 쓴다.
  const got = await fetchOnce(path, (raw: unknown) => parseDetail(req.kind, raw), cached?.etag ?? null, REQUEST_TIMEOUT_MS);
  if (got.kind === 'error') {
    reply({ kind: 'error', error: got.error });
    return;
  }
  const entry = got.kind === 'ready' ? { env: got.value, etag: got.etag } : cached;
  if (!entry) {
    reply({ kind: 'error', error: { kind: 'http', status: 304, message: '캐시 없이 304 응답', path, retrying: false } });
    return;
  }
  detailCache.delete(path);
  detailCache.set(path, entry);
  while (detailCache.size > INSTRUMENT_CACHE_LIMIT) detailCache.delete(detailCache.keys().next().value as string);
  reply({ kind: 'ready', env: entry.env });
}

/** 같은 계산(`snapshot`)이 아닌 쪽이 오면 첫 쪽부터 다시 받는 횟수 상한. */
const PAGED_RESTARTS = 2;

interface PagedPage {
  offset: number;
  count: number;
  total: number;
  next_offset: number | null;
  snapshot: string;
}

/**
 * 쪽으로 오는 요청형 조회(셋업 검색 · 종목 발굴 행) — 서버가 1MB 봉투에 맞춰 나눠 준다(2026-10-26: 미장 셋업 4,508행 중 529행,
 * 국장 종목 발굴 1,256행 중 200행만 오던 것). 첫 쪽(ETag — 304 면 지난 합본) 뒤 `next_offset` 이 없을 때까지 같은 `snapshot` 의
 * 다음 쪽을 받아 행을 이어 붙인 한 봉투를 화면에 준다. 다른 계산의 쪽이 오면(서버가 그사이 새로 계산) 첫 쪽부터 다시. 쪽 하나라도
 * 못 받으면 오류 — 잘린 목록을 전부처럼 보이지 않는다.
 */
async function pagedDetail<E extends { data: { rows: unknown[]; page: PagedPage | null } }>(
  path: string,
  parse: (raw: unknown) => E,
  cached: { env: DetailEnvelope; etag: string | null } | null,
  reply: (outcome: DetailOutcome) => void,
): Promise<void> {
  for (let attempt = 0; attempt <= PAGED_RESTARTS; attempt++) {
    const first = await fetchOnce(path, parse, attempt === 0 ? (cached?.etag ?? null) : null, HEAVY_REQUEST_TIMEOUT_MS);
    if (first.kind === 'error') {
      reply({ kind: 'error', error: first.error });
      return;
    }
    if (first.kind === 'not-modified') {
      if (cached) {
        reply({ kind: 'ready', env: cached.env });
        return;
      }
      continue;
    }
    const head = first.value;
    const rows = [...head.data.rows];
    let page = head.data.page;
    let moved = false;
    while (page && page.next_offset !== null) {
      const next = `${path}&offset=${page.next_offset}&snapshot=${encodeURIComponent(page.snapshot)}`;
      const got = await fetchOnce(next, parse, null, HEAVY_REQUEST_TIMEOUT_MS);
      if (got.kind === 'error') {
        reply({ kind: 'error', error: got.error });
        return;
      }
      const gp = got.kind === 'ready' ? got.value.data.page : null;
      if (got.kind !== 'ready' || !gp || gp.snapshot !== page.snapshot || gp.offset !== page.next_offset) {
        moved = true;
        break;
      }
      rows.push(...got.value.data.rows);
      page = gp;
    }
    if (moved) continue;
    const env = { ...head, data: { ...head.data, rows, page: page ? { ...page, offset: 0, count: rows.length } : null } } as unknown as DetailEnvelope;
    detailCache.delete(path);
    detailCache.set(path, { env, etag: first.etag });
    while (detailCache.size > INSTRUMENT_CACHE_LIMIT) detailCache.delete(detailCache.keys().next().value as string);
    reply({ kind: 'ready', env });
    return;
  }
  reply({ kind: 'error', error: { kind: 'http', status: null, message: '목록을 쪽으로 받는 사이 서버가 새로 계산함 — 다시 받기', path, retrying: false } });
}

/** §21 관계망 — 주제가 아니라 한 번 조회(서버 메모리에서 만든다, 재시도는 화면의 [다시 시도]). */
async function relations(id: number, req: RelationsRequest): Promise<void> {
  const path = relationsPath(req);
  const reply = (outcome: RelationsOutcome) => scope.postMessage({ t: 'relations', id, outcome });
  if (fixture !== null) {
    const f = await loadFixtures();
    const golden = f.fixtureRelations(req);
    if (golden === null) {
      reply({ kind: 'error', error: { kind: 'not_found', status: null, message: `${FIXTURE_NO_GOLDEN} — ${f.FIXTURE_RELATIONS_SCOPE}`, path, retrying: false } });
      return;
    }
    try {
      reply({ kind: 'ready', env: parseRelationshipGraph(structuredClone(golden)) });
    } catch (e) {
      const message = e instanceof ContractError ? `계약 불일치 — ${e.message}` : errorText(e);
      reply({ kind: 'error', error: { kind: 'contract', status: null, message, path, retrying: false } });
    }
    return;
  }
  const got = await fetchOnce(path, parseRelationshipGraph, null);
  if (got.kind === 'ready') reply({ kind: 'ready', env: got.value });
  else if (got.kind === 'error') reply({ kind: 'error', error: got.error });
}

/** §21.1 분야 구성 한 쪽 — 주제가 아니라 한 번 조회(서버 메모리에서 만든다). */
async function field(id: number, req: FieldRequest): Promise<void> {
  const path = fieldPath(req);
  const reply = (outcome: FieldOutcome) => scope.postMessage({ t: 'field', id, outcome });
  if (fixture !== null) {
    const f = await loadFixtures();
    const golden = f.fixtureField(req);
    if (golden === null) {
      reply({ kind: 'error', error: { kind: 'not_found', status: null, message: `${FIXTURE_NO_GOLDEN} — ${f.FIXTURE_FIELD_SCOPE}`, path, retrying: false } });
      return;
    }
    try {
      reply({ kind: 'ready', env: parseFieldMembers(structuredClone(golden)) });
    } catch (e) {
      const message = e instanceof ContractError ? `계약 불일치 — ${e.message}` : errorText(e);
      reply({ kind: 'error', error: { kind: 'contract', status: null, message, path, retrying: false } });
    }
    return;
  }
  const got = await fetchOnce(path, parseFieldMembers, null);
  if (got.kind === 'ready') reply({ kind: 'ready', env: got.value });
  else if (got.kind === 'error') reply({ kind: 'error', error: got.error });
}

/** §21.3 부모 대비 상대 추세 회전 — 주제가 아니라 한 번 조회(서버 메모리에서 만든다). */
async function rotation(id: number, req: RotationRequest): Promise<void> {
  const path = rotationPath(req);
  const reply = (outcome: RotationOutcome) => scope.postMessage({ t: 'rotation', id, outcome });
  if (fixture !== null) {
    const f = await loadFixtures();
    const golden = f.fixtureRotation(req);
    if (golden === null) {
      reply({ kind: 'error', error: { kind: 'not_found', status: null, message: `${FIXTURE_NO_GOLDEN} — ${f.FIXTURE_ROTATION_SCOPE}`, path, retrying: false } });
      return;
    }
    try {
      reply({ kind: 'ready', env: parseRotation(structuredClone(golden)) });
    } catch (e) {
      const message = e instanceof ContractError ? `계약 불일치 — ${e.message}` : errorText(e);
      reply({ kind: 'error', error: { kind: 'contract', status: null, message, path, retrying: false } });
    }
    return;
  }
  const got = await fetchOnce(path, parseRotation, null);
  if (got.kind === 'ready') reply({ kind: 'ready', env: got.value });
  else if (got.kind === 'error') reply({ kind: 'error', error: got.error });
}

/** §26.4 · 26.5 펀드 · ETF 분기 섹터 포지셔닝(N-PORT) — 한 번 조회(8f 가 계산해 둔 표). 예제 모드에는 Rust 골든이 아직 없다. */
async function fundPositioning(id: number, market: 'KR' | 'US'): Promise<void> {
  const path = sectorFlowPath(market);
  const reply = (outcome: FundPositioningOutcome) => scope.postMessage({ t: 'fundPositioning', id, outcome });
  if (fixture !== null) {
    reply({ kind: 'error', error: { kind: 'not_found', status: null, message: `${FIXTURE_NO_GOLDEN} — N-PORT 섹터 경로 골든 전(8f)`, path, retrying: false } });
    return;
  }
  const got = await fetchOnce(path, parseNportSectorFlow, null);
  if (got.kind === 'ready') reply({ kind: 'ready', env: got.value });
  else if (got.kind === 'error') reply({ kind: 'error', error: got.error });
}

// ─────────────────────────────── 검색 ───────────────────────────────

let searchCtrl: AbortController | null = null;

async function search(id: number, q: string, limit: number): Promise<void> {
  searchCtrl?.abort();
  const ctrl = new AbortController();
  searchCtrl = ctrl;
  const t0 = performance.now();
  const path = `${SEARCH_PATH}?q=${encodeURIComponent(q)}&limit=${limit}`;
  const fail = (error: Omit<FetchError, 'retrying'>) =>
    scope.postMessage({ t: 'search', id, outcome: { kind: 'error', error: { ...error, retrying: false } } });
  try {
    let body: unknown;
    if (fixture !== null) {
      body = structuredClone((await loadFixtures()).fixtureSearch(fixture, q));
    } else {
      const got = await timedFetch(origin + path, { headers: { Accept: 'application/json' }, cache: 'no-store', credentials: 'same-origin' }, readResponse, ctrl.signal);
      if (got.kind === 'not-modified' || got.kind === 'http') {
        const status = got.kind === 'http' ? got.status : 304;
        const snippet = got.kind === 'http' ? got.snippet : '';
        fail({
          kind: status === 404 ? 'not_found' : 'http',
          status,
          message: status === 404 ? `경로 없음${snippet ? ` · ${snippet}` : ''}` : snippet || (got.kind === 'http' ? got.statusText : '') || '서버 오류',
          path,
        });
        return;
      }
      if (got.kind === 'bad-json') {
        fail({ kind: 'parse', status: got.status, message: got.message, path });
        return;
      }
      body = got.body;
    }
    const env = parseSymbolSearch(body);
    if (ctrl.signal.aborted) return;
    scope.postMessage({ t: 'search', id, outcome: { kind: 'ready', env, ms: Math.round(performance.now() - t0) } });
  } catch (e) {
    if (e instanceof RequestTimeout) fail(timeoutError(path));
    else if (ctrl.signal.aborted) return;
    else if (e instanceof ContractError) fail({ kind: 'contract', status: null, message: `계약 불일치 — ${e.message}`, path });
    else fail({ kind: 'network', status: null, message: `네트워크 오류 — ${errorText(e)}`, path });
  } finally {
    if (searchCtrl === ctrl) searchCtrl = null;
  }
}

// ─────────────────────────────── 메시지 처리 ───────────────────────────────

scope.addEventListener('message', (event) => {
  const m = event.data;
  switch (m.t) {
    case 'init':
      origin = m.origin;
      fixture = import.meta.env.DEV ? m.fixture : null;
      fixtureDelayMs = fixture !== null ? m.fixtureDelayMs : 0;
      void fetchTopic('safety');
      void fetchTopic('indexStrip');
      void fetchTopic('health');
      void fetchTopic('marketSession');
      void fetchTopic('alertFeedKr');
      void fetchTopic('alertFeedUs');
      connect();
      if (fixture === null) startPolling();
      dictionaryTimer = setTimeout(warmDictionary, DICTIONARY_IDLE_DELAY_MS);
      break;
    case 'refetch':
      runtime[m.topic].attempt = 0;
      void fetchTopic(m.topic);
      break;
    case 'demand': {
      const next = new Set(m.topics);
      // 새로 요구된 주제만 받는다(이미 요구 중이면 WS 가 최신으로 유지한다).
      for (const id of next) if (!demanded.has(id)) void fetchTopic(id);
      demanded = next;
      break;
    }
    case 'runtime':
      void runtimeDetail(m.id, m.req);
      break;
    case 'instrument':
      void instrument(m.id, m.req);
      break;
    case 'detail':
      void detail(m.id, m.req);
      break;
    case 'relations':
      void relations(m.id, m.req);
      break;
    case 'field':
      void field(m.id, m.req);
      break;
    case 'rotation':
      void rotation(m.id, m.req);
      break;
    case 'fundPositioning':
      void fundPositioning(m.id, m.market);
      break;
    case 'warm-dictionary':
      warmDictionary();
      break;
    case 'watch':
      watching = { market: m.market, symbol: m.symbol, days: m.days };
      sendWatch();
      break;
    case 'unwatch':
      if (watching) {
        watching = null;
        sendWatch();
      }
      break;
    case 'expose':
      if (m.items.length) exposures[m.source].set(m.owner, m.items);
      else exposures[m.source].delete(m.owner);
      scheduleExpose();
      break;
    case 'search':
      void search(m.id, m.q, m.limit);
      break;
    case 'lookup':
      if (dictionaryIndex) {
        scope.postMessage({ t: 'lookup', id: m.id, ref: resolveLookup(m.market, m.code), dictionary: 'ready' });
      } else {
        pendingLookups.push({ id: m.id, market: m.market, code: m.code });
        if (!runtime.symbolDictionary.started) warmDictionary();
        else if (runtime.symbolDictionary.ctrl === null) flushLookups();
      }
      break;
  }
});
