/**
 * 데이터 Worker — 수신·JSON 해석·계약 검증·조건부 GET·WS 변경 알림을 메인 스레드 밖에서 처리한다.
 *
 * - 조건부 GET: 받은 `ETag` 헤더(`W/"<snapshot_id>"`)를 그대로 `If-None-Match` 로 되돌려 보내 304 면 캐시 유지.
 *   ETag 헤더가 없던 응답은 조건부로 묻지 않는다(검증자를 지어내지 않음).
 * - `/ws/v1` invalidate(topic = safety·index_strip·symbols)를 받으면 그 주제만 재조회, seq 가 건너뛰면 전 주제 재조회.
 * - 주기 조회(§14): health 는 15초마다. 스트림이 5초 넘게 붙어 있지 않으면(연결 전·끊김·재연결 중) safety·index_strip 도
 *   다시 붙을 때까지 15초마다.
 * - 네트워크 오류·5xx·408·429 는 지수 백오프로 자동 재시도, 404·그 밖의 4xx·계약 불일치는 재시도하지 않는다.
 * - FIXTURE 모드는 개발 빌드(import.meta.env.DEV)에서만 — 운영 번들에는 예제 코드가 들어가지 않고, 네트워크 실패를
 *   예제로 대체하는 경로도 없다.
 */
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
  FALLBACK_POLL_MS,
  HEALTH_POLL_MS,
  SEARCH_PATH,
  STREAM_DOWN_CAUTION_MS,
  TOPICS,
  TOPIC_IDS,
  WS_PATH,
  backoffDelay,
  isRetryableStatus,
  planWsMessage,
  type DictionaryMeta,
  type FetchError,
  type FixtureVariant,
  type FromWorker,
  type ToWorker,
  type TopicEnvelopes,
  type TopicId,
  type TopicState,
  type WsState,
} from './protocol';

interface WorkerScope {
  postMessage(message: FromWorker): void;
  addEventListener(type: 'message', listener: (event: MessageEvent<ToWorker>) => void): void;
}

const scope = self as unknown as WorkerScope;

type Fixtures = typeof import('../fixtures/index');
type AnyEnvelope = TopicEnvelopes[TopicId];

const PARSERS: { [K in TopicId]: (raw: unknown) => TopicEnvelopes[K] } = {
  health: parseHealth,
  safety: parseSafety,
  indexStrip: parseIndexStrip,
  symbolDictionary: parseSymbolDictionary,
};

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

function post(id: TopicId, state: TopicState<AnyEnvelope>): void {
  if (id === 'symbolDictionary') {
    const env = state.env as SymbolDictionaryEnvelope | null;
    const meta = env ? dictionaryMeta(env) : null;
    let out: TopicState<DictionaryMeta>;
    if (state.kind === 'ready' && meta) out = { ...state, env: meta };
    else if (state.kind === 'loading') out = { ...state, env: meta };
    else if (state.kind === 'error') out = { ...state, env: meta };
    else out = { kind: 'idle', env: null };
    scope.postMessage({ t: 'dictionary', state: out });
    return;
  }
  // 메시지 판별자 = 주제 id. 각 주제의 상태 타입은 PARSERS 가 보장한다.
  scope.postMessage({ t: id, state } as FromWorker);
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
    void fetchTopic(id);
  }, delay);
  r.lastError = { ...error, retrying: true };
  post(id, { kind: 'error', env: r.env, error: r.lastError, at: Date.now(), retryAt: Date.now() + delay });
}

function failFinal(id: TopicId, error: Omit<FetchError, 'retrying'>): void {
  const r = runtime[id];
  clearTimer(r);
  r.lastError = { ...error, retrying: false };
  post(id, { kind: 'error', env: r.env, error: r.lastError, at: Date.now(), retryAt: null });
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
  post(id, { kind: 'loading', env: r.env, since: Date.now(), lastError: r.lastError });
  try {
    if (fixture !== null) {
      const fixtures = await loadFixtures();
      const env = PARSERS[id](structuredClone(fixtures.fixtureTopic(fixture, id)));
      accept(id, env, null);
      return;
    }
    const headers: Record<string, string> = { Accept: 'application/json' };
    if (r.etag !== null && r.env !== null) headers['If-None-Match'] = r.etag;
    const res = await fetch(origin + path, {
      headers,
      cache: 'no-store',
      credentials: 'same-origin',
      signal: ctrl.signal,
    });
    if (res.status === 304 && r.env !== null) {
      r.attempt = 0;
      r.lastError = null;
      post(id, { kind: 'ready', env: r.env, receivedAt: r.receivedAt, checkedAt: Date.now() });
      return;
    }
    if (!res.ok) {
      const snippet = await bodySnippet(res);
      if (res.status === 404) {
        failFinal(id, { kind: 'not_found', status: 404, message: `경로 없음${snippet ? ` · ${snippet}` : ''}`, path });
        return;
      }
      const error = { kind: 'http' as const, status: res.status, message: snippet || res.statusText || '서버 오류', path };
      if (isRetryableStatus(res.status)) failRetry(id, error);
      else failFinal(id, error);
      return;
    }
    let body: unknown;
    try {
      body = await res.json();
    } catch (e) {
      failRetry(id, { kind: 'parse', status: res.status, message: `JSON 해석 실패 — ${errorText(e)}`, path });
      return;
    }
    const env = PARSERS[id](body);
    accept(id, env, res.headers.get('ETag'));
  } catch (e) {
    if (ctrl.signal.aborted) return;
    if (e instanceof ContractError) {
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

function refetchAll(): void {
  for (const id of TOPIC_IDS) {
    // 사전은 이미 받기 시작한 경우에만 재검증한다(부팅 예산).
    if (id === 'symbolDictionary' && !runtime.symbolDictionary.started) continue;
    void fetchTopic(id);
  }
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
    msg = parseWsMessage(JSON.parse(data));
  } catch (e) {
    postWs({ rejected: ws.rejected + 1, lastMessageAt: now });
    log('warn', `WS: 계약에 맞지 않는 메시지를 버림 — ${errorText(e)}`);
    return;
  }
  const plan = planWsMessage(ws.seq, msg, (topic) => runtime[topic].env?.snapshot_id ?? null);
  if (msg.type === 'hello') {
    wsAttempt = 0;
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
    if (plan.topic === 'symbolDictionary' && !runtime.symbolDictionary.started) return;
    void fetchTopic(plan.topic);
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
  // 스트림이 붙어 있지 않으면 변경 알림을 못 받는다 — 다시 붙을 때까지 셸 값을 직접 다시 묻는다.
  setInterval(() => {
    if (ws.downSince === null || Date.now() - ws.downSince < STREAM_DOWN_CAUTION_MS) return;
    void fetchTopic('safety');
    void fetchTopic('indexStrip');
  }, FALLBACK_POLL_MS);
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
      const res = await fetch(origin + path, {
        headers: { Accept: 'application/json' },
        cache: 'no-store',
        credentials: 'same-origin',
        signal: ctrl.signal,
      });
      if (!res.ok) {
        const snippet = await bodySnippet(res);
        fail({
          kind: res.status === 404 ? 'not_found' : 'http',
          status: res.status,
          message: res.status === 404 ? `경로 없음${snippet ? ` · ${snippet}` : ''}` : snippet || res.statusText || '서버 오류',
          path,
        });
        return;
      }
      try {
        body = await res.json();
      } catch (e) {
        fail({ kind: 'parse', status: res.status, message: `JSON 해석 실패 — ${errorText(e)}`, path });
        return;
      }
    }
    const env = parseSymbolSearch(body);
    if (ctrl.signal.aborted) return;
    scope.postMessage({ t: 'search', id, outcome: { kind: 'ready', env, ms: Math.round(performance.now() - t0) } });
  } catch (e) {
    if (ctrl.signal.aborted) return;
    if (e instanceof ContractError) fail({ kind: 'contract', status: null, message: `계약 불일치 — ${e.message}`, path });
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
      void fetchTopic('safety');
      void fetchTopic('indexStrip');
      void fetchTopic('health');
      connect();
      if (fixture === null) startPolling();
      dictionaryTimer = setTimeout(warmDictionary, DICTIONARY_IDLE_DELAY_MS);
      break;
    case 'refetch':
      runtime[m.topic].attempt = 0;
      void fetchTopic(m.topic);
      break;
    case 'warm-dictionary':
      warmDictionary();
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
