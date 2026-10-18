/**
 * 예제 조회 모델 — 개발 빌드의 `?fixtures=1|a|b` 전용(운영 번들에 들어가지 않는다).
 * 값은 손으로 쓰지 않는다: Rust 생산자 골든(`rust/stock-host/tests/fixtures/legacy/golden/*.json` — 생산자가 테스트 원천으로
 * 실제로 만든 `data`·`files`)을 §14 봉투에 싸서 쓴다. 여기서 채우는 것은 봉투(snapshot_id·generated_at·mtime)와
 * health 의 요청 시점 몫(`ws`·`importer` — server.rs `health()` 가 붙이는 필드)뿐이다. `source.kind = "FIXTURE"`.
 * vitest 도 같은 봉투로 계약 가드와 주의 판정을 돌린다(생산자 출력이 바뀌면 테스트가 먼저 깨진다).
 */
import automationA from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/automation_now_a.json';
import briefingA from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/briefing_now_a.json';
import calendarA from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/calendar_now_a.json';
import candidatesTop5A from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/candidates_top5_now_a.json';
import eventRadarA from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/event_radar_now_a.json';
import healthCore from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/health.json';
import stripA from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/index_strip_now_a.json';
import stripB from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/index_strip_now_b.json';
import safetyA from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/safety_now_a.json';
import safetyB from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/safety_now_b.json';
import sectorFlowA from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/sector_flow_now_a.json';
import marketContextA from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/market_context_now_a.json';
import marketSessionA from '../../../../../rust/stock-host/tests/fixtures/market_session/golden/market_session_now_a.json';
import marketSessionB from '../../../../../rust/stock-host/tests/fixtures/market_session/golden/market_session_now_b.json';
import reportFactsPage from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/session_report_facts_page.json';
import reportIndex from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/session_report_index.json';
import reportIntradayLatest from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/session_report_intraday_latest.json';
import dictionary from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/symbol_dictionary.json';
import searchSamsung from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/symbol_search_samsung.json';
import runtimeAccountKr from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_account_kr.json';
import runtimeAccountUs from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_account_us.json';
import runtimeAutoKr from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_auto_kr.json';
import runtimeAutoUs from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_auto_us.json';
import runtimeCandidateKr from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_candidate_kr.json';
import runtimeHealth from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_health.json';
import runtimeLaneKrClosed from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_lane_kr_closed.json';
import runtimeNoTradeUs from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_no_trade_us.json';
import runtimePositionKr from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_position_kr.json';
import runtimePortfolioKr from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_portfolio_kr.json';
import runtimePortfolioUs from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_portfolio_us.json';
import alertFeedKr from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/alert_feed_kr.json';
import alertFeedUs from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/alert_feed_us.json';
import runtimeReviewKr from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_review_kr.json';
import runtimeReviewUs from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_review_us.json';
import runtimeMeasureKr from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_measure_kr.json';
import runtimeMeasureUs from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_measure_us.json';
import runtimeAttributionKr from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_review_attribution_kr.json';
import runtimeAttributionUs from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_review_attribution_us.json';
import runtimeAttributionAll from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_review_attribution_all.json';
import runtimeHoldingEventsKr from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_holding_events_kr.json';
import runtimeHoldingEventsKrStopped from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_holding_events_kr_stopped.json';
import runtimeHoldingEventsUs from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_holding_events_us.json';
import { RUNTIME_OBSERVATIONS } from './runtimeObservations';
import { RUNTIME_GATES } from './runtimeGates';
import { PORTFOLIO_RISK } from './portfolioRisk';
import { SCENARIO_BOARD } from './scenarioBoard';
import { SETUP_PERFORMANCE } from './setupPerformance';
import { MACRO_PANEL, MACRO_PANEL_NOW } from './macroPanel';
import { SETUP_SCREEN } from './setups';
import type { DetailRequest } from '../data/scenarioRequest';
import safetyRunnerRust from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/safety_runner_rust.json';
import discoverKr from '../../../../../rust/stock-host/tests/fixtures/discover/golden/discover_kr.json';
import discoverUs from '../../../../../rust/stock-host/tests/fixtures/discover/golden/discover_us.json';
import screenerGolden from '../../../../../rust/stock-host/tests/fixtures/discover/golden/screener.json';
import watchlistGolden from '../../../../../rust/stock-host/tests/fixtures/discover/golden/watchlist.json';
import accountA from '../../../../../rust/stock-host/tests/fixtures/stage6/golden/account_now_a.json';
import dataHealthA from '../../../../../rust/stock-host/tests/fixtures/stage6/golden/data_health_now_a.json';
import logTailA from '../../../../../rust/stock-host/tests/fixtures/stage6/golden/log_tail_now_a.json';
import atlasKnowledge from '../../../../../rust/stock-host/tests/fixtures/atlas/golden/knowledge.json';
import atlasMapKr from '../../../../../rust/stock-host/tests/fixtures/atlas/golden/market_map_kr.json';
import atlasMapUs from '../../../../../rust/stock-host/tests/fixtures/atlas/golden/market_map_us.json';
import atlasRelationsKr005930 from '../../../../../rust/stock-host/tests/fixtures/atlas/golden/relations_kr_005930.json';
import atlasRelationsKr088980 from '../../../../../rust/stock-host/tests/fixtures/atlas/golden/relations_kr_088980.json';
import atlasRelationsUsNvda from '../../../../../rust/stock-host/tests/fixtures/atlas/golden/relations_us_nvda.json';
import atlasLibrary from '../../../../../rust/stock-host/tests/fixtures/atlas/golden/report_library.json';
import atlasRelationsKr005380 from '../../../../../rust/stock-host/tests/fixtures/atlas/golden/relations_kr_005380.json';
import atlasSectorTree from '../../../../../rust/stock-host/tests/fixtures/atlas/golden/sector_tree.json';
import atlasGraphKr from '../../../../../rust/stock-host/tests/fixtures/atlas/golden/sector_graph_kr.json';
import atlasGraphUs from '../../../../../rust/stock-host/tests/fixtures/atlas/golden/sector_graph_us.json';
import atlasRelationsKr005930d1 from '../../../../../rust/stock-host/tests/fixtures/atlas/golden/relations_kr_005930_d1.json';
import atlasRelationsUsNvdaD1 from '../../../../../rust/stock-host/tests/fixtures/atlas/golden/relations_us_nvda_d1.json';
import atlasRelationsKr105560 from '../../../../../rust/stock-host/tests/fixtures/atlas/golden/relations_kr_105560.json';
import atlasFieldKrElec from '../../../../../rust/stock-host/tests/fixtures/atlas/golden/field_kr_elec.json';
import atlasRotationKrMarket from '../../../../../rust/stock-host/tests/fixtures/atlas/golden/rotation_kr_market.json';
import atlasRotationKrElec from '../../../../../rust/stock-host/tests/fixtures/atlas/golden/rotation_kr_field_elec.json';
import atlasFieldUsSemis from '../../../../../rust/stock-host/tests/fixtures/atlas/golden/field_us_semis.json';
import type { FieldRequest, RelationsRequest } from '../data/atlas';
import type { RotationRequest } from '../data/atlasRotation';
import type { FactsRequest, FixtureVariant, ReportRequest, TopicId } from '../data/protocol';
import type { RuntimeRequest } from '../data/runtime';
import type { InstrumentRequest } from '../data/instrument';
import { fixtureInstrument as instrumentGolden } from './instrument';

interface GoldenFile {
  name: string;
  path: string;
  status: string;
  blank_reason: string | null;
}

interface Golden {
  data: unknown;
  files: GoldenFile[];
}

/** 골든을 평가한 시각(생산자 테스트의 now_a · now_b) — 봉투의 generated_at. */
export const GOLDEN_NOW: Record<FixtureVariant, string> = {
  a: '2026-09-23T03:02:00Z',
  b: '2026-09-25T00:00:00Z',
};

export const GOLDEN_SAFETY: Record<FixtureVariant, Golden> = { a: safetyA, b: safetyB };
export const GOLDEN_STRIP: Record<FixtureVariant, Golden> = { a: stripA, b: stripB };
/** 세션 칩 골든 — 생산자 테스트(surface_market_session.rs)가 now_a(국장 정규 · 미장 마감) · now_b(국장 휴장 · 미장 마감)에 계산한 값. */
export const GOLDEN_MARKET_SESSION: Record<FixtureVariant, Golden> = { a: marketSessionA, b: marketSessionB };

/** §14 봉투로 싼다(mtime 은 골든에 없어 null — 계약상 허용). */
export function goldenEnvelope(schema: string, snapshotId: string, generatedAt: string, golden: Golden) {
  return {
    schema,
    snapshot_id: snapshotId,
    generated_at: generatedAt,
    source: { kind: 'FIXTURE', files: golden.files.map((f) => ({ ...f, mtime: null })) },
    data: golden.data,
  };
}

export interface ImporterPart {
  alive: boolean | null;
  last_tick_at: string | null;
  blank_reason: string | null;
}

/** health = 임포터가 만든 몫(골든) + 요청 시점 몫(server.rs `health()` 가 붙이는 ws·importer). */
export function healthEnvelope(variant: FixtureVariant, importer?: ImporterPart) {
  const data = {
    ...healthCore,
    ws: { clients: 0, sent: 0, dropped: 0 },
    importer: importer ?? { alive: true, last_tick_at: GOLDEN_NOW[variant], blank_reason: null },
  };
  return goldenEnvelope('ui.health.v1', `f1a0c3e5b7d90${variant}01`, GOLDEN_NOW[variant], { data, files: healthCore.sources });
}

/**
 * 생산자 골든 테스트가 기계마다 달라 고정하지 않은 값의 자리표시(`surface_briefing.rs` — 미장 장부 mtime · 리포트 파일 크기).
 * 골든에는 값이 없으므로 예제에서는 null(값 미상)로 둔다 — 계약상 두 필드 모두 null 허용.
 */
const GOLDEN_PLACEHOLDERS = new Set(['<book mtime>', '<file size>', '<commit instant>']);

function unpinned(value: unknown): unknown {
  if (typeof value === 'string') return GOLDEN_PLACEHOLDERS.has(value) ? null : value;
  if (Array.isArray(value)) return value.map(unpinned);
  if (value !== null && typeof value === 'object') {
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, unpinned(v)]));
  }
  return value;
}

/** §15 골든(생산자 테스트 now_a 기준 — now_b 골든은 후보 전체 목록뿐이라 브리핑 주제에는 없다). */
const GOLDEN_BRIEF: Partial<Record<TopicId, { schema: string; golden: Golden }>> = {
  briefing: { schema: 'ui.briefing.v1', golden: briefingA },
  sectorFlow: { schema: 'ui.sector_flow.v1', golden: sectorFlowA },
  calendar: { schema: 'ui.calendar.v1', golden: calendarA },
  eventRadar: { schema: 'ui.event_radar.v1', golden: eventRadarA },
  automation: { schema: 'ui.automation.v1', golden: automationA },
  candidates: { schema: 'ui.candidate_row.v1', golden: candidatesTop5A },
  sessionReports: { schema: 'ui.session_report_index.v1', golden: reportIndex },
  marketContext: { schema: 'ui.market_context.v1', golden: marketContextA },
};

const BRIEF_SNAPSHOT: Partial<Record<TopicId, string>> = {
  briefing: '06',
  sectorFlow: '07',
  calendar: '08',
  eventRadar: '09',
  automation: '0a',
  candidates: '0b',
  sessionReports: '0c',
  marketContext: '0d',
};

/** 골든이 있는 주제의 예제 봉투. 골든이 없는 주제·변형(§15 브리핑의 now_b)은 null — 화면은 "FIXTURE 골든 없음". */
export function fixtureTopic(variant: FixtureVariant, id: TopicId): unknown {
  switch (id) {
    case 'health':
      return healthEnvelope(variant);
    case 'marketSession':
      return goldenEnvelope('ui.market_session.v1', `f1a0c3e5b7d90${variant}05`, GOLDEN_NOW[variant], GOLDEN_MARKET_SESSION[variant]);
    case 'safety':
      return goldenEnvelope('ui.safety.v1', `f1a0c3e5b7d90${variant}02`, GOLDEN_NOW[variant], GOLDEN_SAFETY[variant]);
    case 'indexStrip':
      return goldenEnvelope('ui.index_strip.v1', `f1a0c3e5b7d90${variant}03`, GOLDEN_NOW[variant], GOLDEN_STRIP[variant]);
    case 'symbolDictionary':
      return goldenEnvelope('ui.symbol_dictionary.v1', 'f1a0c3e5b7d90004', GOLDEN_NOW[variant], dictionary);
    case 'runtimeAutoKr':
    case 'runtimeAutoUs':
    case 'runtimeAccountKr':
    case 'runtimeAccountUs':
    case 'runtimeSystem':
      return runtimeEnvelope(id);
    case 'discoverKr':
    case 'discoverUs':
    case 'watchlist':
    case 'screener':
      return discoverEnvelope(id);
    case 'account':
    case 'systemData':
    case 'systemLogs':
      return stage6Envelope(id);
    case 'atlasMapKr':
    case 'atlasMapUs':
    case 'atlasKnowledge':
    case 'atlasLibrary':
    case 'atlasSectors':
    case 'atlasGraphKr':
    case 'atlasGraphUs':
      return atlasEnvelope(id);
    // DESK-1018 C4 알림 센터 — 생산자 골든(golden_alert_feed_both_markets, 3db135899): 국장 = 네 단계 · 보호 체결 ×2 접힘 · 끈 ④ 1, 미장 = ②③④ · 실적 일정 공백.
    case 'alertFeedKr':
      return goldenEnvelope('ui.alert_feed.v1', 'f1a0c3e5b7d91f0b', RUNTIME_GOLDEN_NOW, alertFeedKr as Golden);
    // DESK-1018 C5 매크로 패널 — 손으로 쓴 견본(`macroPanel.ts`, Rust 골든은 G4 생산), 브리핑 주제라 now_a 만.
    case 'macroPanel':
      return variant === 'a' ? goldenEnvelope('ui.macro_panel.v1', 'f1a0c3e5b7d90a0e', MACRO_PANEL_NOW, MACRO_PANEL as unknown as Golden) : null;
    case 'alertFeedUs':
      return goldenEnvelope('ui.alert_feed.v1', 'f1a0c3e5b7d91f0c', RUNTIME_GOLDEN_NOW, alertFeedUs as Golden);
    default: {
      const brief = GOLDEN_BRIEF[id];
      if (!brief || variant !== 'a') return null;
      return goldenEnvelope(brief.schema, `f1a0c3e5b7d90a${BRIEF_SNAPSHOT[id]}`, GOLDEN_NOW.a, unpinned(brief.golden) as Golden);
    }
  }
}

/** 세션 리포트 본문 골든 = 2026-09-23 장중(INTRADAY)의 마지막 차수 하나 — 차수를 비우거나(= 마지막) 같은 차수를 물으면 그 골든, 그 밖은 null. */
export function fixtureReport(variant: FixtureVariant, req: ReportRequest): unknown {
  const d = reportIntradayLatest.data;
  const same = req.date === d.session_date && req.kind === d.kind && (req.sequence === null || req.sequence === d.sequence);
  if (variant !== 'a' || !same) return null;
  return goldenEnvelope('ui.session_report.v1', 'f1a0c3e5b7d90a0d', GOLDEN_NOW.a, reportIntradayLatest);
}

/** facts 페이지 골든은 한 구간뿐(scenario_changes · scenario_transition_events · offset 100 · limit 50) — 같은 구간 요청만. */
export function fixtureFacts(variant: FixtureVariant, req: FactsRequest): unknown {
  const d = reportFactsPage.data;
  const same =
    req.date === d.session_date &&
    req.kind === d.kind &&
    req.sequence === d.sequence &&
    req.section === d.section &&
    req.label === d.label &&
    req.offset === d.offset &&
    req.limit === d.limit;
  if (variant !== 'a' || !same) return null;
  return goldenEnvelope('ui.session_report_facts.v1', 'f1a0c3e5b7d90a0e', GOLDEN_NOW.a, reportFactsPage);
}

/** 예제에 없는 리포트·facts 요청의 사유(어떤 골든이 있는지). */
export const FIXTURE_REPORT_SCOPE = `FIXTURE 골든 = ${reportIntradayLatest.data.session_date} ${reportIntradayLatest.data.kind} ${reportIntradayLatest.data.sequence}차 본문 · facts ${reportFactsPage.data.section}/${reportFactsPage.data.label} offset ${reportFactsPage.data.offset} limit ${reportFactsPage.data.limit} 한 구간뿐(now_a)`;

/** 골든 검색은 한 건("삼성")뿐 — 그 밖의 검색어는 결과 0건 + 사유(실검색은 서버 몫). */
export function fixtureSearch(variant: FixtureVariant, q: string): unknown {
  const data =
    q.trim() === searchSamsung.query
      ? searchSamsung
      : {
          query: q,
          results: [],
          universe_count: dictionary.data.universe_count,
          blank_reason: `FIXTURE 모드: 골든 검색 결과는 "${searchSamsung.query}" 하나뿐 — 실검색은 서버(ui.symbol_search.v1)`,
        };
  return goldenEnvelope('ui.symbol_search.v1', 'f1a0c3e5b7d90005', GOLDEN_NOW[variant], { data, files: dictionary.files });
}

// ─────────────────────────────── §16 러너 원천 ───────────────────────────────

/**
 * §16 러너 원천 골든(`rust/stock-host/tests/fixtures/runtime/golden/` — `surface_runtime.rs` 가 실제 쓰기 경로로 채운 상태 폴더를
 * 읽기 전용 어댑터로 읽은 `data`·`files`). 상태 폴더 경로는 골든에서 `<state>` 로 바뀌어 있다. 두 변형이 같은 골든을 쓴다.
 */
const GOLDEN_RUNTIME: Record<'runtimeAutoKr' | 'runtimeAutoUs' | 'runtimeAccountKr' | 'runtimeAccountUs' | 'runtimeSystem', { schema: string; golden: Golden; id: string }> = {
  runtimeAutoKr: { schema: 'ui.runtime_auto.v1', golden: runtimeAutoKr as Golden, id: 'f1a0c3e5b7d91a01' },
  runtimeAutoUs: { schema: 'ui.runtime_auto.v1', golden: runtimeAutoUs as Golden, id: 'f1a0c3e5b7d91a02' },
  runtimeAccountKr: { schema: 'ui.runtime_account.v1', golden: runtimeAccountKr as Golden, id: 'f1a0c3e5b7d91a03' },
  runtimeAccountUs: { schema: 'ui.runtime_account.v1', golden: runtimeAccountUs as Golden, id: 'f1a0c3e5b7d91a04' },
  runtimeSystem: { schema: 'ui.runtime_health.v1', golden: runtimeHealth as Golden, id: 'f1a0c3e5b7d91a05' },
};

/** 러너 골든이 평가된 시각(생산자 테스트 `NOW_US` — world 시계 기준). */
export const RUNTIME_GOLDEN_NOW = '2023-11-14T22:13:21Z';

function runtimeEnvelope(id: keyof typeof GOLDEN_RUNTIME) {
  const g = GOLDEN_RUNTIME[id];
  return goldenEnvelope(g.schema, g.id, RUNTIME_GOLDEN_NOW, g.golden);
}

/** Rust 러너 기준 `ui.safety.v1.runner`(§16) 골든 — 셸 safety 골든에 끼워 쓰는 예제용. */
export const GOLDEN_RUNNER_RUST = safetyRunnerRust;

/** STR-31 §6 셋업 검색 견본(손으로 쓴 것 — `setups.ts`). 거름은 서버처럼 행에 건다, facets 건수는 그 시장 실행 전체 그대로. */
export function fixtureSetups(_variant: FixtureVariant, req: DetailRequest): unknown {
  if (req.kind !== 'setups') return null;
  const base = structuredClone(req.market === 'KR' ? SETUP_SCREEN.kr : SETUP_SCREEN.us) as { rows: Record<string, unknown>[] };
  base.rows = base.rows.filter((r) =>
    (['setup', 'timing', 'archetype', 'bucket'] as const).every((k) => req[k] === null || r[k] === req[k]),
  );
  return goldenEnvelope('ui.setup_screen.v1', req.market === 'KR' ? 'f1a0c3e5b7d91f01' : 'f1a0c3e5b7d91f02', RUNTIME_GOLDEN_NOW, { data: base, files: [] } as unknown as Golden);
}

/** 요청 때 읽는 러너 모델 골든은 한 건씩(국장 종결 레인 · 국장 대기 후보 · 국장 포지션 · 미장 미진입) — 같은 요청만. */
export function fixtureRuntime(_variant: FixtureVariant, req: RuntimeRequest): unknown {
  const wrap = (schema: string, id: string, golden: Golden) => goldenEnvelope(schema, id, RUNTIME_GOLDEN_NOW, golden);
  switch (req.kind) {
    case 'lane':
      return req.market === 'KR' && req.lane === 'CLOSED' && req.offset === 0 ? wrap('ui.runtime_lane.v1', 'f1a0c3e5b7d91b01', runtimeLaneKrClosed as Golden) : null;
    case 'candidate':
      return req.id === runtimeCandidateKr.data.candidate.candidate_id ? wrap('ui.runtime_candidate.v1', 'f1a0c3e5b7d91b02', runtimeCandidateKr as Golden) : null;
    case 'position':
      return req.id === runtimePositionKr.data.position.position_id ? wrap('ui.runtime_position.v1', 'f1a0c3e5b7d91b03', runtimePositionKr as Golden) : null;
    case 'noTrade':
      return req.market === 'US' && req.reason === null && req.offset === 0 ? wrap('ui.runtime_no_trade.v1', 'f1a0c3e5b7d91b04', runtimeNoTradeUs as Golden) : null;
    // §18 — 두 시장 모두 골든(`surface_review.rs`: 국장 = 청산 1 · 보유 1 · 봉인 세션 · trial, 미장 = 같은 깊이의 빈 장부).
    case 'portfolio':
      return req.market === 'KR'
        ? wrap('ui.runtime_portfolio.v1', 'f1a0c3e5b7d91c01', runtimePortfolioKr as Golden)
        : wrap('ui.runtime_portfolio.v1', 'f1a0c3e5b7d91c02', runtimePortfolioUs as Golden);
    case 'review':
      return req.market === 'KR'
        ? wrap('ui.runtime_review.v1', 'f1a0c3e5b7d91c03', runtimeReviewKr as Golden)
        : wrap('ui.runtime_review.v1', 'f1a0c3e5b7d91c04', runtimeReviewUs as Golden);
    // §18.1 — 세 범위 골든(`surface_review_attribution.rs`: 국장 = 합성 로트 4 · 후보 6 · 미진입 2, 미장 = 빈 장부, 통합). 기간은 전체만.
    case 'attribution': {
      if (req.period !== 'ALL') return null;
      const golden = req.market === 'KR' ? runtimeAttributionKr : req.market === 'US' ? runtimeAttributionUs : runtimeAttributionAll;
      const id = req.market === 'KR' ? 'f1a0c3e5b7d91c05' : req.market === 'US' ? 'f1a0c3e5b7d91c06' : 'f1a0c3e5b7d91c07';
      return wrap('ui.runtime_review_attribution.v1', id, golden as Golden);
    }
    // STR-9 보유 일정 — `surface_holding_events.rs`: 국장 = 보유 1(오늘 실적 추정 · 거래정지) · 미장 = 보유 0(축 미지원·원천 없음).
    case 'holdingEvents':
      return req.market === 'KR'
        ? wrap('ui.runtime_holding_events.v1', 'f1a0c3e5b7d91d01', runtimeHoldingEventsKr as Golden)
        : wrap('ui.runtime_holding_events.v1', 'f1a0c3e5b7d91d02', runtimeHoldingEventsUs as Golden);
    // 정합 4 러너 관측 — 손으로 쓴 견본(`runtimeObservations.ts`): 국장 = 차단 1 · 제외 2 · 기록기 실패 1회, 미장 = 집합 모름(null).
    case 'observations':
      return req.market === 'KR'
        ? wrap('ui.runtime_observations.v1', 'f1a0c3e5b7d91e01', RUNTIME_OBSERVATIONS.kr as unknown as Golden)
        : wrap('ui.runtime_observations.v1', 'f1a0c3e5b7d91e02', RUNTIME_OBSERVATIONS.us as unknown as Golden);
    // 정합 5 러너 게이트 미리보기 — 손으로 쓴 견본(`runtimeGates.ts`): 국장 = 거절 1 · 통과 1 · 미리보기 안 됨 1, 미장 = 기준 기록 없음(null).
    case 'gates':
      return req.market === 'KR'
        ? wrap('ui.runtime_gates.v1', 'f1a0c3e5b7d91e03', RUNTIME_GATES.kr as unknown as Golden)
        : wrap('ui.runtime_gates.v1', 'f1a0c3e5b7d91e04', RUNTIME_GATES.us as unknown as Golden);
    // §16 목표 측정 — Rust 골든(`surface_review.rs` golden_measure_for_both_markets, 같은 러너 세계): 국장 = 닫힌 lot 1(1R 없음) ·
    // 마감 점 한 주, 미장 = 빈 장부.
    case 'measure':
      return req.market === 'KR'
        ? wrap('ui.runtime_measure.v1', 'f1a0c3e5b7d91f05', runtimeMeasureKr as Golden)
        : wrap('ui.runtime_measure.v1', 'f1a0c3e5b7d91f06', runtimeMeasureUs as Golden);
    // DESK-1018 C3 포트 위험 — 손으로 쓴 견본(`portfolioRisk.ts`): 국장 = 보유 3 · 오늘 다 판 1 · 평가 전 1, 미장 = 계좌 없음.
    case 'portfolioRisk':
      return req.market === 'KR'
        ? wrap('ui.portfolio_risk.v1', 'f1a0c3e5b7d91f07', PORTFOLIO_RISK.kr as unknown as Golden)
        : wrap('ui.portfolio_risk.v1', 'f1a0c3e5b7d91f08', PORTFOLIO_RISK.us as unknown as Golden);
    // DESK-1018 C7 시나리오 보드 — 손으로 쓴 견본(`scenarioBoard.ts`): 국장 = 로트 2 · 후보 3, 미장 = 열린 것 없음.
    case 'scenarioBoard':
      return req.market === 'KR'
        ? wrap('ui.scenario_board.v1', 'f1a0c3e5b7d91f09', SCENARIO_BOARD.kr as unknown as Golden)
        : wrap('ui.scenario_board.v1', 'f1a0c3e5b7d91f0a', SCENARIO_BOARD.us as unknown as Golden);
    // DESK-1018 C8 셋업 성과판 — 손으로 쓴 견본(`setupPerformance.ts`): 국장 = Shadow 계좌 하나(셋업 쌍 · 검출기 행), 미장 = 계좌 없음.
    case 'setupPerformance':
      return req.market === 'KR'
        ? wrap('ui.setup_performance.v1', 'f1a0c3e5b7d91f0b', SETUP_PERFORMANCE.kr as unknown as Golden)
        : wrap('ui.setup_performance.v1', 'f1a0c3e5b7d91f0c', SETUP_PERFORMANCE.us as unknown as Golden);
  }
}

/** §18 골든을 그대로(테스트가 가드에 통과시킨다). */
export const GOLDEN_REVIEW = {
  portfolioKr: runtimePortfolioKr as Golden,
  portfolioUs: runtimePortfolioUs as Golden,
  reviewKr: runtimeReviewKr as Golden,
  reviewUs: runtimeReviewUs as Golden,
  attributionKr: runtimeAttributionKr as Golden,
  attributionUs: runtimeAttributionUs as Golden,
  attributionAll: runtimeAttributionAll as Golden,
};

/** STR-9 보유 일정 골든(`surface_holding_events.rs`) — 서비스 중 국장·미장 + 러너가 멈춘 국장(보유 모름). */
export const GOLDEN_HOLDING_EVENTS = {
  kr: runtimeHoldingEventsKr as Golden,
  us: runtimeHoldingEventsUs as Golden,
  krStopped: runtimeHoldingEventsKrStopped as Golden,
};

export const FIXTURE_RUNTIME_SCOPE = `FIXTURE 골든 = 국장 종결 레인 · 후보 ${runtimeCandidateKr.data.candidate.candidate_id} · 포지션 ${runtimePositionKr.data.position.position_id} · 미장 미진입(전부) 한 건씩 · 포트폴리오·복기 두 시장 · 복기 귀인 세 범위(기간 전체) · 보유 일정 두 시장 · 목표 측정 두 시장`;

// ─────────────────────────────── §17 시장 후보 ───────────────────────────────

/**
 * §17 골든(`rust/stock-host/tests/fixtures/discover/golden/` — `surface_discover.rs` 가 stage-1 export 에 단계 4 생산자 열을 더하고
 * 실제 쓰기 경로로 채운 러너 상태 폴더를 함께 읽은 `data`·`files`). 러너 상태 폴더는 `<state>`, 저장소 루트는 `<repo>` 로 바뀌어 있다.
 * 생산자 테스트의 시계는 now_a(2026-09-23T03:02:00Z)다.
 */
const GOLDEN_DISCOVER: Record<'discoverKr' | 'discoverUs' | 'watchlist' | 'screener', { schema: string; golden: Golden; id: string }> = {
  discoverKr: { schema: 'ui.discover.v1', golden: discoverKr as Golden, id: 'f1a0c3e5b7d91c01' },
  discoverUs: { schema: 'ui.discover.v1', golden: discoverUs as Golden, id: 'f1a0c3e5b7d91c02' },
  watchlist: { schema: 'ui.watchlist.v1', golden: watchlistGolden as Golden, id: 'f1a0c3e5b7d91c03' },
  screener: { schema: 'ui.screener.v1', golden: screenerGolden as Golden, id: 'f1a0c3e5b7d91c04' },
};

export function discoverEnvelope(id: keyof typeof GOLDEN_DISCOVER) {
  const g = GOLDEN_DISCOVER[id];
  return goldenEnvelope(g.schema, g.id, GOLDEN_NOW.a, g.golden);
}

/** §19 종목분석 골든(국장 005930 · 미장 NVDA) — 변형(now_a·now_b)과 무관한 한 벌. */
export { FIXTURE_INSTRUMENT_SCOPE } from './instrument';
export function fixtureInstrument(_variant: FixtureVariant, req: InstrumentRequest): unknown {
  return instrumentGolden(req);
}

// ─────────────────────────────── §20 단계 6 ───────────────────────────────

/**
 * §20 골든(`rust/stock-host/tests/fixtures/stage6/golden/` — `surface_account_system.rs` 가 합성 원천을 읽어 만든 `data`·`files`).
 * 평가 시각 = 2026-09-25 15:00 KST(now_a). lake 커밋 시각은 쓰는 쪽의 벽시계라 골든에서 `<commit instant>` → null.
 */
export const STAGE6_GOLDEN_NOW = '2026-09-25T06:00:00Z';

const GOLDEN_STAGE6: Record<'account' | 'systemData' | 'systemLogs', { schema: string; golden: Golden; id: string }> = {
  account: { schema: 'ui.account.v1', golden: accountA as Golden, id: 'f1a0c3e5b7d96a01' },
  systemData: { schema: 'ui.data_health.v1', golden: dataHealthA as Golden, id: 'f1a0c3e5b7d96a02' },
  systemLogs: { schema: 'ui.log_tail.v1', golden: logTailA as Golden, id: 'f1a0c3e5b7d96a03' },
};

function stage6Envelope(id: keyof typeof GOLDEN_STAGE6) {
  const g = GOLDEN_STAGE6[id];
  return goldenEnvelope(g.schema, g.id, STAGE6_GOLDEN_NOW, unpinned(g.golden) as Golden);
}
// ─────────────────────────────── §21 지도·자료실 ───────────────────────────────

/**
 * §21 골든(`rust/stock-host/tests/fixtures/atlas/golden/` — `surface_atlas.rs` 가 합성 저장소·레이크·배포 설정을 읽어 만든
 * `data`·`files`). 저장소 경로는 `<repo>` 로 바뀌어 있다. 두 변형이 같은 골든을 쓴다.
 */
const GOLDEN_ATLAS: Record<'atlasMapKr' | 'atlasMapUs' | 'atlasKnowledge' | 'atlasLibrary' | 'atlasSectors' | 'atlasGraphKr' | 'atlasGraphUs', { schema: string; golden: Golden; id: string }> = {
  atlasMapKr: { schema: 'ui.market_map.v1', golden: atlasMapKr as Golden, id: 'f1a0c3e5b7d92a01' },
  atlasMapUs: { schema: 'ui.market_map.v1', golden: atlasMapUs as Golden, id: 'f1a0c3e5b7d92a02' },
  atlasKnowledge: { schema: 'ui.knowledge.v1', golden: atlasKnowledge as Golden, id: 'f1a0c3e5b7d92a03' },
  atlasLibrary: { schema: 'ui.report_library.v1', golden: atlasLibrary as Golden, id: 'f1a0c3e5b7d92a04' },
  atlasSectors: { schema: 'ui.sector_tree.v1', golden: atlasSectorTree as Golden, id: 'f1a0c3e5b7d92a05' },
  atlasGraphKr: { schema: 'ui.sector_graph.v1', golden: atlasGraphKr as Golden, id: 'f1a0c3e5b7d92a06' },
  atlasGraphUs: { schema: 'ui.sector_graph.v1', golden: atlasGraphUs as Golden, id: 'f1a0c3e5b7d92a07' },
};

/** 지도 골든이 평가된 시각(`surface_atlas.rs` `NOW_US`). */
export const ATLAS_GOLDEN_NOW = '2026-09-26T00:00:00Z';

export function atlasEnvelope(id: keyof typeof GOLDEN_ATLAS) {
  const g = GOLDEN_ATLAS[id];
  return goldenEnvelope(g.schema, g.id, ATLAS_GOLDEN_NOW, g.golden);
}

/** 관계망 골든은 세 건(국장 005930 2단계 · 미장 NVDA 2단계 · 국장 088980 1단계) — 같은 종목·단계만. */
export function fixtureRelations(req: RelationsRequest): unknown {
  const wrap = (golden: Golden, id: string) => goldenEnvelope('ui.relationship_graph.v1', id, ATLAS_GOLDEN_NOW, golden);
  if (req.market === 'KR' && req.code === '005930' && req.depth === 2) return wrap(atlasRelationsKr005930 as Golden, 'f1a0c3e5b7d92b01');
  if (req.market === 'US' && req.code.toUpperCase() === 'NVDA' && req.depth === 2) return wrap(atlasRelationsUsNvda as Golden, 'f1a0c3e5b7d92b02');
  if (req.market === 'KR' && req.code === '088980' && req.depth === 1) return wrap(atlasRelationsKr088980 as Golden, 'f1a0c3e5b7d92b03');
  if (req.market === 'KR' && req.code === '005380' && req.depth === 1) return wrap(atlasRelationsKr005380 as Golden, 'f1a0c3e5b7d92b04');
  if (req.market === 'KR' && req.code === '005930' && req.depth === 1) return wrap(atlasRelationsKr005930d1 as Golden, 'f1a0c3e5b7d92b05');
  if (req.market === 'US' && req.code.toUpperCase() === 'NVDA' && req.depth === 1) return wrap(atlasRelationsUsNvdaD1 as Golden, 'f1a0c3e5b7d92b06');
  if (req.market === 'KR' && req.code === '105560' && req.depth === 1) return wrap(atlasRelationsKr105560 as Golden, 'f1a0c3e5b7d92b07');
  return null;
}

export const FIXTURE_RELATIONS_SCOPE = 'FIXTURE 골든 = 국장 005930(2단계) · 미장 NVDA(2단계) · 국장 088980(1단계) · 국장 005380(1단계) 네 건';

/** §21.1 분야 구성 골든 두 건(첫 쪽, 기본 30행) — 같은 분야의 첫 쪽만. */
export function fixtureField(req: FieldRequest): unknown {
  const wrap = (golden: Golden, id: string) => goldenEnvelope('ui.field_members.v1', id, ATLAS_GOLDEN_NOW, golden);
  if (req.offset !== 0) return null;
  if (req.market === 'KR' && req.id === 'KR:ELEC') return wrap(atlasFieldKrElec as Golden, 'f1a0c3e5b7d92c01');
  if (req.market === 'US' && req.id === 'US:Technology|Semiconductors') return wrap(atlasFieldUsSemis as Golden, 'f1a0c3e5b7d92c02');
  return null;
}

export const FIXTURE_FIELD_SCOPE = 'FIXTURE 골든 = 국장 KR:ELEC · 미장 US:Technology|Semiconductors 첫 쪽';

/** §21.3 회전 골든(Rust `rotation_kr_*` — 330세션 합성 레이크, 문서 본문만 저장돼 출처 파일 목록은 비운다). 그 밖의 단계는 없음. */
export function fixtureRotation(req: RotationRequest): unknown {
  const wrap = (data: unknown, id: string) => goldenEnvelope('ui.rs_rotation.v1', id, ATLAS_GOLDEN_NOW, { data, files: [] } as unknown as Golden);
  if (req.market !== 'KR') return null;
  if (req.parent.kind === 'MARKET') return wrap(atlasRotationKrMarket, 'f1a0c3e5b7d92d01');
  if (req.parent.kind === 'FIELD' && req.parent.id === 'KR:ELEC') return wrap(atlasRotationKrElec, 'f1a0c3e5b7d92d02');
  return null;
}

export const FIXTURE_ROTATION_SCOPE = 'FIXTURE 골든 = 국장 시장 단계(60세션) · 국장 KR:ELEC 분야 단계';
