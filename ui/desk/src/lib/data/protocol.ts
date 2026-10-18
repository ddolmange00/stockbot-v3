/**
 * 메인 스레드 ↔ 데이터 Worker 메시지 계약.
 * 모든 fetch·JSON 해석·계약 검증은 Worker 안에서 한다. 메인 스레드는 검증된 조회 모델만 받는다.
 */
import type {
  AutomationEnvelope,
  BriefingEnvelope,
  CalendarEnvelope,
  CandidateEnvelope,
  EventRadarEnvelope,
  ReportFactsEnvelope,
  ReportKind,
  SectorFlowEnvelope,
  SessionReportEnvelope,
  SessionReportIndexEnvelope,
} from './briefing';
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
import type { ExposeSource, ExposedItem } from './expose';
import type { DiscoverEnvelope, ScreenerEnvelope, WatchlistEnvelope } from './discover';
import type {
  FieldMembersEnvelope,
  FieldRequest,
  KnowledgeEnvelope,
  MarketMapEnvelope,
  RelationshipGraphEnvelope,
  RelationsRequest,
  ReportLibraryEnvelope,
  SectorTreeEnvelope,
  SectorGraphEnvelope,
} from './atlas';
import type { RotationEnvelope, RotationRequest } from './atlasRotation';
import type { NportSectorFlowEnvelope } from './nport';
import type { AtlasIntradayEnvelope } from './atlasIntraday';
import type { MarketContextEnvelope } from './market_context';
import type { MarketSessionEnvelope } from './marketSession';
import type { RuntimeAccountEnvelope, RuntimeAutoEnvelope, RuntimeDetailEnvelope, RuntimeHealthEnvelope, RuntimeRequest } from './runtime';
import type { InstrumentEnvelope, InstrumentRequest } from './instrument';
import type { DetailEnvelope, DetailRequest } from './scenarioRequest';
import type { AccountEnvelope, DataHealthEnvelope, LogTailEnvelope } from './stage6';
import type { LiveError, LiveMessage } from './live';
import type { AlertFeedEnvelope } from './alertFeed';
import type { MacroPanelEnvelope } from './macroPanel';

/**
 * 구독 주제. `path` = §14·§15 GET 경로, `ws` = `/ws/v1` invalidate 의 topic 값(health 는 주제가 아니라 주기 조회).
 * `symbols` 는 사전과 검색이 함께 쓰는 원천이다(검색은 캐시하지 않아 사전만 다시 받는다).
 * 셸 주제(health·safety·indexStrip·marketSession)는 부팅부터 늘, 브리핑 주제(§15)는 브리핑 페이지가 열려 있는 동안만 받는다.
 */
export const TOPICS = {
  health: { path: '/api/v1/health', schema: SCHEMA.health, ws: null },
  /** T4 세션 칩 — 서버가 요청 때 거래소 달력으로 계산(WS 주제 아님, health 처럼 주기 조회). */
  marketSession: { path: '/api/v1/market-session', schema: SCHEMA.marketSession, ws: null },
  safety: { path: '/api/v1/safety', schema: SCHEMA.safety, ws: 'safety' },
  indexStrip: { path: '/api/v1/index-strip', schema: SCHEMA.indexStrip, ws: 'index_strip' },
  symbolDictionary: { path: '/api/v1/symbols/dictionary', schema: SCHEMA.symbolDictionary, ws: 'symbols' },
  briefing: { path: '/api/v1/briefing', schema: SCHEMA.briefing, ws: 'briefing' },
  sectorFlow: { path: '/api/v1/sector-flow', schema: SCHEMA.sectorFlow, ws: 'sector_flow' },
  calendar: { path: '/api/v1/calendar', schema: SCHEMA.calendar, ws: 'calendar' },
  eventRadar: { path: '/api/v1/events', schema: SCHEMA.eventRadar, ws: 'event_radar' },
  automation: { path: '/api/v1/automation/summary', schema: SCHEMA.automation, ws: 'automation' },
  /** §15 검수 반영: top5 와 full 은 topic 을 나눈다(`candidates_top5` · `candidates_full`) — 보드는 top5 만. */
  candidates: { path: '/api/v1/candidates?view=top5', schema: SCHEMA.candidates, ws: 'candidates_top5' },
  sessionReports: { path: '/api/v1/briefing/reports', schema: SCHEMA.sessionReportIndex, ws: 'session_reports' },
  /** DAT-22 시장 맥락 — lake 의 시장 범위 feature(시장 폭 · VKOSPI · 장전 예상 · KOSPI 공포·탐욕). */
  marketContext: { path: '/api/v1/market-context', schema: SCHEMA.marketContext, ws: 'market_context' },
  /** DESK-1018 C5 매크로 패널 — 금리 · 환율·달러 · 변동성 · 원유 · 섹터 ETF · 업종 지수(서버 틱마다 물질화, 바뀌면 WS invalidate). */
  macroPanel: { path: '/api/v1/macro-panel', schema: SCHEMA.macroPanel, ws: 'macro_panel' },
  /** §16 러너 원천(`source.kind = RUNTIME`) — 시장마다 한 주제(자본은 시장별로만). */
  runtimeAutoKr: { path: '/api/v1/runtime/auto?market=KR', schema: SCHEMA.runtimeAuto, ws: 'runtime_auto_kr' },
  runtimeAutoUs: { path: '/api/v1/runtime/auto?market=US', schema: SCHEMA.runtimeAuto, ws: 'runtime_auto_us' },
  runtimeAccountKr: { path: '/api/v1/runtime/account?market=KR', schema: SCHEMA.runtimeAccount, ws: 'runtime_account_kr' },
  runtimeAccountUs: { path: '/api/v1/runtime/account?market=US', schema: SCHEMA.runtimeAccount, ws: 'runtime_account_us' },
  runtimeSystem: { path: '/api/v1/runtime/system', schema: SCHEMA.runtimeHealth, ws: 'runtime_system' },
  /** §17 시장 후보(스캔 export + 러너 사실) — 시장마다 한 주제, 관심종목·검색식은 두 시장이 한 응답. */
  discoverKr: { path: '/api/v1/discover?market=KR', schema: SCHEMA.discover, ws: 'discover_kr' },
  discoverUs: { path: '/api/v1/discover?market=US', schema: SCHEMA.discover, ws: 'discover_us' },
  watchlist: { path: '/api/v1/watchlist', schema: SCHEMA.watchlist, ws: 'watchlist' },
  screener: { path: '/api/v1/screener', schema: SCHEMA.screener, ws: 'screener' },
  /** §20 단계 6 — Toss 실계좌(읽기 전용, `LEGACY_IMPORT`) · 시스템 데이터 · 로그 꼬리. 폴링 없이 WS invalidate 로만 다시 받는다. */
  account: { path: '/api/v1/account', schema: SCHEMA.account, ws: 'account' },
  systemData: { path: '/api/v1/system/data', schema: SCHEMA.dataHealth, ws: 'data_health' },
  systemLogs: { path: '/api/v1/system/logs', schema: SCHEMA.logTail, ws: 'system_logs' },
  /** §21 지도·자료실 — 지도는 시장마다 한 주제(실데이터 원문 국장 약 210KB · 미장 약 560KB, br 52·149KB). */
  atlasMapKr: { path: '/api/v1/atlas/map?market=KR', schema: SCHEMA.marketMap, ws: 'atlas_map_kr' },
  atlasMapUs: { path: '/api/v1/atlas/map?market=US', schema: SCHEMA.marketMap, ws: 'atlas_map_us' },
  atlasKnowledge: { path: '/api/v1/atlas/knowledge', schema: SCHEMA.knowledge, ws: 'atlas_knowledge' },
  atlasLibrary: { path: '/api/v1/atlas/library', schema: SCHEMA.reportLibrary, ws: 'atlas_library' },
  /** §21.1 관계망 — 두 시장 섹터 → 분야 계층·상대강도 한 문서(실데이터 원문 358KB · br 29KB). */
  atlasSectors: { path: '/api/v1/atlas/sectors', schema: SCHEMA.sectorTree, ws: 'atlas_sectors' },
  /** §21.2 관계망 그래프 — 시장마다 한 문서(실데이터 원문 국장 311KB · 미장 847KB, br 89·228KB). */
  atlasGraphKr: { path: '/api/v1/atlas/graph?market=KR', schema: SCHEMA.sectorGraph, ws: 'atlas_graph_kr' },
  atlasGraphUs: { path: '/api/v1/atlas/graph?market=US', schema: SCHEMA.sectorGraph, ws: 'atlas_graph_us' },
  /** 시장 지도 장중 등락 — 수집기 스윕(국장 60 s · 미장 90 s)이 움직일 때만 다시 받는다(국장 ≈ 2,700 종목 행). */
  atlasIntradayKr: { path: '/api/v1/atlas/intraday?market=KR', schema: SCHEMA.atlasIntraday, ws: 'atlas_intraday_kr' },
  atlasIntradayUs: { path: '/api/v1/atlas/intraday?market=US', schema: SCHEMA.atlasIntraday, ws: 'atlas_intraday_us' },
  /**
   * DESK-1018 C4 알림 센터 — 셸 주제(종 숫자는 늘 보인다), 시장마다 한 문서. 서버가 요청 때 러너 기록 · 공시 목록에서 계산하고 WS 주제가 없어
   * 주기 조회(바뀌지 않았으면 304 — 본문에 요청 시각이 없다).
   */
  alertFeedKr: { path: '/api/v1/runtime/alert-feed?market=KR', schema: SCHEMA.alertFeed, ws: null },
  alertFeedUs: { path: '/api/v1/runtime/alert-feed?market=US', schema: SCHEMA.alertFeed, ws: null },
} as const satisfies Record<string, { path: string; schema: SchemaName; ws: string | null }>;

/** 브리핑 페이지 주제(§15) — 네 서브탭이 같이 쓴다(오늘 보드 합계 전송 ≈ 31KB). */
export const BRIEF_TOPICS = ['briefing', 'sectorFlow', 'calendar', 'eventRadar', 'automation', 'candidates', 'sessionReports', 'marketContext', 'macroPanel'] as const;
export type BriefTopicId = (typeof BRIEF_TOPICS)[number];

/** §16 러너 원천 주제 — 자동매매·계좌·시스템 페이지(와 P-10)가 열려 있는 동안만 받는다. */
export const RUNTIME_TOPICS = ['runtimeAutoKr', 'runtimeAutoUs', 'runtimeAccountKr', 'runtimeAccountUs', 'runtimeSystem'] as const;
export type RuntimeTopicId = (typeof RUNTIME_TOPICS)[number];

/** §17 시장 후보 주제 — 시장 후보 페이지(와 P-09)가 열려 있는 동안만, 서브탭마다 필요한 것만 받는다. */
export const DISCOVER_TOPICS = ['discoverKr', 'discoverUs', 'watchlist', 'screener'] as const;
export type DiscoverTopicId = (typeof DISCOVER_TOPICS)[number];

/** §20 단계 6 주제 — 계좌·시스템 페이지가 열려 있는 동안만 받는다. */
export const STAGE6_TOPICS = ['account', 'systemData', 'systemLogs'] as const;
export type Stage6TopicId = (typeof STAGE6_TOPICS)[number];

/** §21 지도·자료실 주제 — 지도·자료실 페이지(와 P-13)가 열려 있는 동안만 받는다(지도는 보고 있는 시장 하나만). */
export const ATLAS_TOPICS = [
  'atlasMapKr',
  'atlasMapUs',
  'atlasKnowledge',
  'atlasLibrary',
  'atlasSectors',
  'atlasGraphKr',
  'atlasGraphUs',
  'atlasIntradayKr',
  'atlasIntradayUs',
] as const;
export type AtlasTopicId = (typeof ATLAS_TOPICS)[number];

/** 요구가 있을 때만 받는 주제(셸 주제는 늘 받는다). */
export type DemandTopicId = BriefTopicId | RuntimeTopicId | DiscoverTopicId | Stage6TopicId | AtlasTopicId;
export const DEMAND_TOPICS: readonly DemandTopicId[] = [...BRIEF_TOPICS, ...RUNTIME_TOPICS, ...DISCOVER_TOPICS, ...STAGE6_TOPICS, ...ATLAS_TOPICS];

export const REPORT_PATH = '/api/v1/briefing/report';
export const REPORT_FACTS_PATH = '/api/v1/briefing/report/facts';
/** facts 페이지 한 번의 상한(§15 limit ≤ 200 — 서버가 강제). */
export const FACTS_PAGE_LIMIT = 200;
/** [더보기] 한 번에 받는 값 수 = 서버 facts 기본 limit(§15 구현 반영 "limit 기본 50") = 본문 목록 상한 50. */
export const FACTS_PAGE_SIZE = 50;

/** 모든 GET 의 제한 시간(§15 화면 규칙 — 넘으면 오류 + 재시도, 화면이 멈춘 채 기다리지 않는다). */
export const REQUEST_TIMEOUT_MS = 10_000;
/** 서버가 요청 때 계산하는 무거운 조회(종합 전망 — 첫 계산 0.5~3초, 부하 때 더)의 제한 시간. */
export const HEAVY_REQUEST_TIMEOUT_MS = 20_000;
/**
 * 한 번 조회(주제가 아닌 요청)의 자동 재시도 횟수 — GET 만, 연결 실패·5xx·408·429 일 때 지수 백오프(1초 → 2초).
 * 제한 시간 초과·4xx·계약 불일치는 재시도하지 않고 화면의 [다시]를 기다린다. 주제(구독)는 끝없이 백오프 재시도.
 */
export const ONE_SHOT_RETRIES = 2;

/** §14 화면의 재조회: health 는 15초마다, WS 가 5초 넘게 끊기면 주의 한 건 + safety·index_strip 도 15초마다. */
export const HEALTH_POLL_MS = 15_000;
/** 세션 칩: 15초마다(304 가 대부분) — 전환 시각이 지나면 다음 조회에서 바뀐다. */
export const MARKET_SESSION_POLL_MS = 15_000;
export const FALLBACK_POLL_MS = 15_000;
/** 알림 센터: 15초마다 두 시장(304 가 대부분) — 새 사건은 늦어도 이만큼 뒤 종에 뜬다. */
export const ALERT_FEED_POLL_MS = 15_000;
export const STREAM_DOWN_CAUTION_MS = 5_000;

export type TopicId = keyof typeof TOPICS;
export const TOPIC_IDS = Object.keys(TOPICS) as TopicId[];

export const SEARCH_PATH = '/api/v1/symbols/search';
export const WS_PATH = '/ws/v1';

export interface TopicEnvelopes {
  health: HealthEnvelope;
  marketSession: MarketSessionEnvelope;
  safety: SafetyEnvelope;
  indexStrip: IndexStripEnvelope;
  symbolDictionary: SymbolDictionaryEnvelope;
  briefing: BriefingEnvelope;
  sectorFlow: SectorFlowEnvelope;
  calendar: CalendarEnvelope;
  eventRadar: EventRadarEnvelope;
  automation: AutomationEnvelope;
  candidates: CandidateEnvelope;
  sessionReports: SessionReportIndexEnvelope;
  marketContext: MarketContextEnvelope;
  macroPanel: MacroPanelEnvelope;
  runtimeAutoKr: RuntimeAutoEnvelope;
  runtimeAutoUs: RuntimeAutoEnvelope;
  runtimeAccountKr: RuntimeAccountEnvelope;
  runtimeAccountUs: RuntimeAccountEnvelope;
  runtimeSystem: RuntimeHealthEnvelope;
  discoverKr: DiscoverEnvelope;
  discoverUs: DiscoverEnvelope;
  watchlist: WatchlistEnvelope;
  screener: ScreenerEnvelope;
  account: AccountEnvelope;
  systemData: DataHealthEnvelope;
  systemLogs: LogTailEnvelope;
  atlasMapKr: MarketMapEnvelope;
  atlasMapUs: MarketMapEnvelope;
  atlasKnowledge: KnowledgeEnvelope;
  atlasLibrary: ReportLibraryEnvelope;
  atlasSectors: SectorTreeEnvelope;
  atlasGraphKr: SectorGraphEnvelope;
  atlasGraphUs: SectorGraphEnvelope;
  atlasIntradayKr: AtlasIntradayEnvelope;
  atlasIntradayUs: AtlasIntradayEnvelope;
  alertFeedKr: AlertFeedEnvelope;
  alertFeedUs: AlertFeedEnvelope;
}

export type FetchErrorKind = 'network' | 'timeout' | 'http' | 'not_found' | 'contract' | 'parse' | 'worker';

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

/**
 * Worker → 메인의 주제 상태(전송 모양). 봉투는 새 값을 받았을 때(`ready`)만 싣는다 — 받는 중·실패·304 재검증 때마다
 * 큰 봉투를 다시 복제해 보내지 않는다(§15 검수 반영). 메인이 마지막 봉투를 들고 `mergeTopic` 으로 합친다.
 */
export type TopicWire<E> =
  | { kind: 'idle' }
  | { kind: 'loading'; since: number; lastError: FetchError | null }
  | { kind: 'ready'; env: E; receivedAt: number; checkedAt: number }
  /** 304 — 가진 봉투가 여전히 최신(받은 시각은 그대로, 확인 시각만 새로). */
  | { kind: 'fresh'; checkedAt: number }
  | { kind: 'error'; error: FetchError; at: number; retryAt: number | null };

/** 전송 상태 + 메인이 가진 마지막 상태 → 화면 상태(순수 함수). 봉투는 새 `ready` 가 올 때만 바뀐다. */
export function mergeTopic<E>(prev: TopicState<E>, wire: TopicWire<E>): TopicState<E> {
  switch (wire.kind) {
    case 'idle':
      return { kind: 'idle', env: null };
    case 'loading':
      return { kind: 'loading', env: prev.env, since: wire.since, lastError: wire.lastError };
    case 'ready':
      return wire;
    case 'fresh': {
      if (prev.env === null) return prev;
      const receivedAt = prev.kind === 'ready' ? prev.receivedAt : wire.checkedAt;
      return { kind: 'ready', env: prev.env, receivedAt, checkedAt: wire.checkedAt };
    }
    case 'error':
      return { kind: 'error', env: prev.env, error: wire.error, at: wire.at, retryAt: wire.retryAt };
  }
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

/** 세션 리포트 본문 요청(날짜·종류, sequence 없으면 그 날·종류의 마지막). */
export interface ReportRequest {
  date: string;
  kind: ReportKind;
  sequence: number | null;
}

/** 목록 값 페이지 요청(50행 넘는 사실 목록의 나머지). */
export interface FactsRequest {
  date: string;
  kind: ReportKind;
  sequence: number;
  section: string;
  label: string;
  offset: number;
  limit: number;
}

export type ReportOutcome = { kind: 'ready'; env: SessionReportEnvelope } | { kind: 'error'; error: FetchError };
/** §16 요청 때 읽는 러너 모델(P-02·03·04·05) 한 번. */
export type RuntimeOutcome = { kind: 'ready'; env: RuntimeDetailEnvelope } | { kind: 'error'; error: FetchError };
/** §19 종목분석 조회 모델(요청 때 읽음) 한 번. */
export type InstrumentOutcome = { kind: 'ready'; env: InstrumentEnvelope } | { kind: 'error'; error: FetchError };
export type FactsOutcome = { kind: 'ready'; env: ReportFactsEnvelope } | { kind: 'error'; error: FetchError };
/** 요청형 조회(시나리오 · 셋업 검색) 한 번. */
export type DetailOutcome = { kind: 'ready'; env: DetailEnvelope } | { kind: 'error'; error: FetchError };
/** §21 관계망 한 번(요청 때 만든다). */
export type RelationsOutcome = { kind: 'ready'; env: RelationshipGraphEnvelope } | { kind: 'error'; error: FetchError };
/** §21.1 분야 구성 한 쪽(요청 때 만든다). */
export type FieldOutcome = { kind: 'ready'; env: FieldMembersEnvelope } | { kind: 'error'; error: FetchError };
/** §21.3 부모 대비 상대 추세 회전 한 번(단계 들어갈 때 요청). */
export type RotationOutcome = { kind: 'ready'; env: RotationEnvelope } | { kind: 'error'; error: FetchError };
/** §26.4 · 26.5 펀드 · ETF 분기 섹터 포지셔닝(N-PORT) 한 번 — 계산해 둔 표를 읽는다(축을 고를 때 · 섹터 상세를 열 때). */
export type FundPositioningOutcome = { kind: 'ready'; env: NportSectorFlowEnvelope } | { kind: 'error'; error: FetchError };

/** FIXTURE 변형(개발 빌드 전용) — Rust 골든 now_a · now_b. */
export type FixtureVariant = 'a' | 'b';

export type ToWorker =
  | { t: 'init'; fixture: FixtureVariant | null; origin: string; fixtureDelayMs: number }
  | { t: 'refetch'; topic: TopicId }
  | { t: 'demand'; topics: DemandTopicId[] }
  | { t: 'warm-dictionary' }
  | { t: 'search'; id: number; q: string; limit: number }
  | { t: 'lookup'; id: number; market: string; code: string }
  | { t: 'report'; id: number; req: ReportRequest }
  | { t: 'facts'; id: number; req: FactsRequest }
  | { t: 'runtime'; id: number; req: RuntimeRequest }
  | { t: 'instrument'; id: number; req: InstrumentRequest }
  | { t: 'detail'; id: number; req: DetailRequest }
  | { t: 'relations'; id: number; req: RelationsRequest }
  | { t: 'field'; id: number; req: FieldRequest }
  | { t: 'rotation'; id: number; req: RotationRequest }
  | { t: 'fundPositioning'; id: number; market: 'KR' | 'US' }
  /** 실시간 보기 — 이 종목을 보는 동안(`/ws/v1` watch, 재연결 때 다시 보낸다). */
  | { t: 'watch'; market: 'KR' | 'US'; symbol: string; days: number }
  | { t: 'unwatch' }
  /** ⑩ 데스크 노출 수요 — 부품(owner)의 목록·검색 결과(`/ws/v1` expose, 출처별 합집합; 재연결 때 다시 보낸다). 빈 목록 = 그 부품 끝. */
  | { t: 'expose'; source: ExposeSource; owner: string; items: ExposedItem[] };

export type FromWorker =
  | { t: 'health'; state: TopicWire<HealthEnvelope> }
  | { t: 'marketSession'; state: TopicWire<MarketSessionEnvelope> }
  | { t: 'safety'; state: TopicWire<SafetyEnvelope> }
  | { t: 'indexStrip'; state: TopicWire<IndexStripEnvelope> }
  | { t: 'briefing'; state: TopicWire<BriefingEnvelope> }
  | { t: 'sectorFlow'; state: TopicWire<SectorFlowEnvelope> }
  | { t: 'calendar'; state: TopicWire<CalendarEnvelope> }
  | { t: 'eventRadar'; state: TopicWire<EventRadarEnvelope> }
  | { t: 'automation'; state: TopicWire<AutomationEnvelope> }
  | { t: 'candidates'; state: TopicWire<CandidateEnvelope> }
  | { t: 'sessionReports'; state: TopicWire<SessionReportIndexEnvelope> }
  | { t: 'marketContext'; state: TopicWire<MarketContextEnvelope> }
  | { t: 'macroPanel'; state: TopicWire<MacroPanelEnvelope> }
  | { t: 'runtimeAutoKr'; state: TopicWire<RuntimeAutoEnvelope> }
  | { t: 'runtimeAutoUs'; state: TopicWire<RuntimeAutoEnvelope> }
  | { t: 'runtimeAccountKr'; state: TopicWire<RuntimeAccountEnvelope> }
  | { t: 'runtimeAccountUs'; state: TopicWire<RuntimeAccountEnvelope> }
  | { t: 'runtimeSystem'; state: TopicWire<RuntimeHealthEnvelope> }
  | { t: 'discoverKr'; state: TopicWire<DiscoverEnvelope> }
  | { t: 'discoverUs'; state: TopicWire<DiscoverEnvelope> }
  | { t: 'watchlist'; state: TopicWire<WatchlistEnvelope> }
  | { t: 'screener'; state: TopicWire<ScreenerEnvelope> }
  | { t: 'account'; state: TopicWire<AccountEnvelope> }
  | { t: 'systemData'; state: TopicWire<DataHealthEnvelope> }
  | { t: 'systemLogs'; state: TopicWire<LogTailEnvelope> }
  | { t: 'atlasMapKr'; state: TopicWire<MarketMapEnvelope> }
  | { t: 'atlasMapUs'; state: TopicWire<MarketMapEnvelope> }
  | { t: 'atlasKnowledge'; state: TopicWire<KnowledgeEnvelope> }
  | { t: 'atlasLibrary'; state: TopicWire<ReportLibraryEnvelope> }
  | { t: 'atlasSectors'; state: TopicWire<SectorTreeEnvelope> }
  | { t: 'atlasGraphKr'; state: TopicWire<SectorGraphEnvelope> }
  | { t: 'atlasGraphUs'; state: TopicWire<SectorGraphEnvelope> }
  | { t: 'atlasIntradayKr'; state: TopicWire<AtlasIntradayEnvelope> }
  | { t: 'atlasIntradayUs'; state: TopicWire<AtlasIntradayEnvelope> }
  | { t: 'alertFeedKr'; state: TopicWire<AlertFeedEnvelope> }
  | { t: 'alertFeedUs'; state: TopicWire<AlertFeedEnvelope> }
  | { t: 'dictionary'; state: TopicWire<DictionaryMeta> }
  | { t: 'ws'; state: WsState }
  | { t: 'search'; id: number; outcome: SearchOutcome }
  | { t: 'lookup'; id: number; ref: DictionaryEntry | null; dictionary: 'ready' | 'unavailable' }
  | { t: 'report'; id: number; outcome: ReportOutcome }
  | { t: 'facts'; id: number; outcome: FactsOutcome }
  | { t: 'runtime'; id: number; outcome: RuntimeOutcome }
  | { t: 'instrument'; id: number; outcome: InstrumentOutcome }
  | { t: 'detail'; id: number; outcome: DetailOutcome }
  | { t: 'relations'; id: number; outcome: RelationsOutcome }
  | { t: 'field'; id: number; outcome: FieldOutcome }
  | { t: 'rotation'; id: number; outcome: RotationOutcome }
  | { t: 'fundPositioning'; id: number; outcome: FundPositioningOutcome }
  | { t: 'live'; msg: LiveMessage }
  | { t: 'liveError'; error: LiveError }
  | { t: 'log'; level: 'warn' | 'error'; message: string };

/** 리포트 본문 주소(쿼리 순서 고정 — 캐시 키로도 쓴다). */
export function reportPath(req: ReportRequest): string {
  const q = new URLSearchParams({ date: req.date, kind: req.kind });
  if (req.sequence !== null) q.set('sequence', String(req.sequence));
  return `${REPORT_PATH}?${q.toString()}`;
}

export function factsPath(req: FactsRequest): string {
  const q = new URLSearchParams({
    date: req.date,
    kind: req.kind,
    sequence: String(req.sequence),
    section: req.section,
    label: req.label,
    offset: String(req.offset),
    limit: String(Math.min(req.limit, FACTS_PAGE_LIMIT)),
  });
  return `${REPORT_FACTS_PATH}?${q.toString()}`;
}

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

/** `/ws/v1` invalidate 의 topic(§14 safety·index_strip·symbols · §15 briefing·sector_flow·calendar·event_radar·automation·candidates_top5·session_reports · DAT-22 market_context) → 주제. 모르면 null. */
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
