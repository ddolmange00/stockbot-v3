/**
 * 메인 스레드 ↔ 데이터 Worker 메시지 계약.
 * 모든 fetch·JSON 해석·계약 검증은 Worker 안에서 한다. 메인 스레드는 검증된 조회 모델만 받는다.
 */
import type {
  DictionaryEntry,
  HealthEnvelope,
  IndexStripEnvelope,
  SafetyEnvelope,
  SchemaName,
  SymbolDictionaryEnvelope,
  SymbolSearchEnvelope,
} from './contracts';
import { SCHEMA } from './contracts';

/**
 * 셸이 구독하는 주제. `path` = §14 GET 경로, `ws` = `/ws/v1` invalidate 의 topic 값(health 는 주제가 아니라 주기 조회).
 * `symbols` 는 사전과 검색이 함께 쓰는 원천이다(검색은 캐시하지 않아 사전만 다시 받는다).
 */
export const TOPICS = {
  health: { path: '/api/v1/health', schema: SCHEMA.health, ws: null },
  safety: { path: '/api/v1/safety', schema: SCHEMA.safety, ws: 'safety' },
  indexStrip: { path: '/api/v1/index-strip', schema: SCHEMA.indexStrip, ws: 'index_strip' },
  symbolDictionary: { path: '/api/v1/symbols/dictionary', schema: SCHEMA.symbolDictionary, ws: 'symbols' },
} as const satisfies Record<string, { path: string; schema: SchemaName; ws: string | null }>;

/** §14 화면의 재조회: health 는 15초마다, WS 가 5초 넘게 끊기면 주의 한 건 + safety·index_strip 도 15초마다. */
export const HEALTH_POLL_MS = 15_000;
export const FALLBACK_POLL_MS = 15_000;
export const STREAM_DOWN_CAUTION_MS = 5_000;

export type TopicId = keyof typeof TOPICS;
export const TOPIC_IDS = Object.keys(TOPICS) as TopicId[];
/** 메인 스레드로 본문을 보내는 주제(사전은 크기 때문에 요약만 보낸다). */
export type ShellTopicId = Exclude<TopicId, 'symbolDictionary'>;

export const SEARCH_PATH = '/api/v1/symbols/search';
export const WS_PATH = '/ws/v1';

export interface TopicEnvelopes {
  health: HealthEnvelope;
  safety: SafetyEnvelope;
  indexStrip: IndexStripEnvelope;
  symbolDictionary: SymbolDictionaryEnvelope;
}

export type FetchErrorKind = 'network' | 'http' | 'not_found' | 'contract' | 'parse' | 'worker';

export interface FetchError {
  kind: FetchErrorKind;
  /** HTTP 상태 코드(있을 때). */
  status: number | null;
  /** 화면에 그대로 싣는 사유 한 문장. */
  message: string;
  /** 요청 경로. */
  path: string;
  /** 자동 재시도 예약 여부 — 404·그 밖의 4xx·계약 불일치는 재시도하지 않는다. */
  retrying: boolean;
}

/**
 * 주제 상태. `env` 는 마지막으로 검증을 통과한 조회 모델(없으면 null) — 오류·재요청 중에도 지우지 않는다.
 * 재요청 중(`loading`)에도 직전 실패(`lastError`)를 들고 있어 화면이 실패 문구를 지우지 않는다.
 */
export type TopicState<E> =
  | { kind: 'idle'; env: null }
  | { kind: 'loading'; env: E | null; since: number; lastError: FetchError | null }
  | { kind: 'ready'; env: E; receivedAt: number; checkedAt: number }
  | { kind: 'error'; env: E | null; error: FetchError; at: number; retryAt: number | null };

/** 지금 오류이거나, 오류 뒤 다시 받는 중이면 그 오류(성공하면 null). */
export function currentError<E>(state: TopicState<E>): FetchError | null {
  if (state.kind === 'error') return state.error;
  if (state.kind === 'loading') return state.lastError;
  return null;
}

/** 사전 요약(본문은 Worker 캐시에만 둔다). */
export interface DictionaryMeta {
  count: number;
  universe_count: number | null;
  blank_reason: string | null;
  snapshot_id: string;
  generated_at: string;
}

export type WsStatus = 'idle' | 'disabled' | 'connecting' | 'open' | 'closed';

export interface WsState {
  status: WsStatus;
  /** 마지막으로 적용한 seq(hello 가 기준점). */
  seq: number | null;
  /** 연결 시작 → hello 까지 걸린 시간(ms). */
  helloMs: number | null;
  helloAt: number | null;
  lastMessageAt: number | null;
  /** 끊긴 사유(close code·오류) 또는 비활성 사유. */
  reason: string | null;
  retryAt: number | null;
  /** 스트림이 붙어 있지 않게 된 시각(연결 전·끊김·재연결 중). hello 를 받으면 null. FIXTURE(비활성)도 null. */
  downSince: number | null;
  /** seq 건너뜀으로 전 주제를 재조회한 횟수. */
  gaps: number;
  /** 계약에 맞지 않아 버린 메시지 수. */
  rejected: number;
}

export type SearchOutcome =
  | { kind: 'ready'; env: SymbolSearchEnvelope; ms: number }
  | { kind: 'error'; error: FetchError };

/** FIXTURE 변형(개발 빌드 전용) — Rust 골든 now_a · now_b. */
export type FixtureVariant = 'a' | 'b';

export type ToWorker =
  | { t: 'init'; fixture: FixtureVariant | null; origin: string }
  | { t: 'refetch'; topic: TopicId }
  | { t: 'warm-dictionary' }
  | { t: 'search'; id: number; q: string; limit: number }
  | { t: 'lookup'; id: number; market: string; code: string };

export type FromWorker =
  | { t: 'health'; state: TopicState<HealthEnvelope> }
  | { t: 'safety'; state: TopicState<SafetyEnvelope> }
  | { t: 'indexStrip'; state: TopicState<IndexStripEnvelope> }
  | { t: 'dictionary'; state: TopicState<DictionaryMeta> }
  | { t: 'ws'; state: WsState }
  | { t: 'search'; id: number; outcome: SearchOutcome }
  | { t: 'lookup'; id: number; ref: DictionaryEntry | null; dictionary: 'ready' | 'unavailable' }
  | { t: 'log'; level: 'warn' | 'error'; message: string };

/** 오류 한 줄: "HTTP 404 · 경로 없음 · HTML 응답 …" 또는 "네트워크 오류 — …". */
export function describeError(error: FetchError): string {
  return `${error.status !== null ? `HTTP ${error.status} · ` : ''}${error.message}`;
}

/** 지수 백오프(1s → 30s, ±20% 흔들기). attempt 는 1 부터. */
export function backoffDelay(attempt: number, random: () => number = Math.random): number {
  const base = Math.min(30_000, 1_000 * 2 ** Math.max(0, attempt - 1));
  return Math.round(base * (0.8 + 0.4 * random()));
}

/** 자동 재시도 대상 HTTP 상태: 5xx·408·429. 404 를 포함한 나머지 4xx 는 재시도하지 않는다. */
export function isRetryableStatus(status: number): boolean {
  return status >= 500 || status === 408 || status === 429;
}

/** `/ws/v1` invalidate 의 topic(`safety`·`index_strip`·`symbols`) → 주제. 모르면 null. */
export function topicForWs(topic: string): TopicId | null {
  for (const id of TOPIC_IDS) if (TOPICS[id].ws === topic) return id;
  return null;
}

/**
 * WS 알림 → 재조회 계획(순수 함수).
 * - hello: seq 기준점을 새로 잡고 전 주제 재검증(구독 전·끊긴 동안 놓친 변경을 메운다; ETag 로 대부분 304).
 * - invalidate: seq 가 lastSeq+1 이 아니면 건너뜀 → 전 주제 재조회. 이어지면 해당 주제만, 이미 같은 snapshot 이면 생략.
 * - 모르는 topic 은 전 주제 재조회(놓치는 것보다 한 번 더 받는 쪽) — 호출자가 경고를 남긴다.
 */
export type WsPlan =
  | { refetch: 'all'; seq: number; reason: 'hello' | 'gap' | 'unknown-topic' }
  | { refetch: 'one'; topic: TopicId; seq: number }
  | { refetch: 'none'; seq: number };

export function planWsMessage(
  lastSeq: number | null,
  msg: { type: 'hello'; seq: number } | { type: 'invalidate'; topic: string; snapshot_id: string; seq: number },
  currentSnapshot: (topic: TopicId) => string | null,
): WsPlan {
  if (msg.type === 'hello') return { refetch: 'all', seq: msg.seq, reason: 'hello' };
  if (lastSeq === null || msg.seq !== lastSeq + 1) return { refetch: 'all', seq: msg.seq, reason: 'gap' };
  const topic = topicForWs(msg.topic);
  if (topic === null) return { refetch: 'all', seq: msg.seq, reason: 'unknown-topic' };
  if (currentSnapshot(topic) === msg.snapshot_id) return { refetch: 'none', seq: msg.seq };
  return { refetch: 'one', topic, seq: msg.seq };
}
