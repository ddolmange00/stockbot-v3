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
import dictionary from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/symbol_dictionary.json';
import searchSamsung from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/symbol_search_samsung.json';
import runtimeAccountKr from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_account_kr.json';
import runtimePnlKr from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_pnl_kr.json';
import runtimePnlTossKr from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_pnl_toss_kr.json';
import runtimePnlUs from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_pnl_us.json';
import runtimeAccountUs from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_account_us.json';
import runtimeAutoKr from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_auto_kr.json';
import runtimeAutoUs from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_auto_us.json';
import runtimeCandidateKr from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_candidate_kr.json';
import runtimeCandidateUs from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_candidate_us.json';
import runtimeHealth from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_health.json';
import runtimeLaneKrClosed from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_lane_kr_closed.json';
import runtimePositionKr from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_position_kr.json';
import runtimePositionUs from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_position_us.json';
import runtimePortfolioKr from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_portfolio_kr.json';
import runtimePortfolioUs from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_portfolio_us.json';
import alertFeedKr from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/alert_feed_kr.json';
import alertFeedUs from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/alert_feed_us.json';
import runtimeHoldingEventsKr from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_holding_events_kr.json';
import runtimeHoldingEventsKrStopped from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_holding_events_kr_stopped.json';
import runtimeHoldingEventsUs from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_holding_events_us.json';
import strategiesKr from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/strategies_kr.json';
import { RUNTIME_GATES } from './runtimeGates';
import { PORTFOLIO_RISK } from './portfolioRisk';
import { SCENARIO_BOARD } from './scenarioBoard';
import { AI_SELECTION_DETAIL_KR, AI_SELECTION_KR } from './aiSelection';
import { AI_MEASURE_KR, AI_MEASURE_US, AI_SPEND } from './aiGateOutcome';
import { MACRO_PANEL, MACRO_PANEL_NOW } from './macroPanel';
import { MARKET_DIRECTION, MARKET_DIRECTION_NOW } from './marketDirection';
import { SETUP_SCREEN } from './setups';
import type { DetailRequest } from '../data/scenarioRequest';
import safetyRunnerRust from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/safety_runner_rust.json';
import discoverKr from '../../../../../rust/stock-host/tests/fixtures/discover/golden/discover_kr.json';
import discoverUs from '../../../../../rust/stock-host/tests/fixtures/discover/golden/discover_us.json';
import screenerGolden from '../../../../../rust/stock-host/tests/fixtures/discover/golden/screener.json';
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
import type { FixtureVariant, TopicId } from '../data/protocol';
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
  marketContext: { schema: 'ui.market_context.v1', golden: marketContextA },
};

const BRIEF_SNAPSHOT: Partial<Record<TopicId, string>> = {
  briefing: '06',
  sectorFlow: '07',
  calendar: '08',
  eventRadar: '09',
  automation: '0a',
  candidates: '0b',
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
    // 브리핑 시장 방향 — 손으로 쓴 견본(`marketDirection.ts`), 브리핑 주제라 now_a 만.
    case 'marketDirection':
      return variant === 'a' ? goldenEnvelope('ui.market_direction.v1', 'f1a0c3e5b7d90a1d', MARKET_DIRECTION_NOW, MARKET_DIRECTION as unknown as Golden) : null;
    case 'alertFeedUs':
      return goldenEnvelope('ui.alert_feed.v1', 'f1a0c3e5b7d91f0c', RUNTIME_GOLDEN_NOW, alertFeedUs as Golden);
    default: {
      const brief = GOLDEN_BRIEF[id];
      if (!brief || variant !== 'a') return null;
      return goldenEnvelope(brief.schema, `f1a0c3e5b7d90a${BRIEF_SNAPSHOT[id]}`, GOLDEN_NOW.a, unpinned(brief.golden) as Golden);
    }
  }
}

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
      // 두 시장 같은 깊이(DESK-1101-RUN P0-9 — 자동매매 목록 줄은 누구 · 거리만, 나머지는 이 서랍).
      if (req.id === runtimeCandidateKr.data.candidate.candidate_id) return wrap('ui.runtime_candidate.v1', 'f1a0c3e5b7d91b02', runtimeCandidateKr as Golden);
      return req.id === runtimeCandidateUs.data.candidate.candidate_id ? wrap('ui.runtime_candidate.v1', 'f1a0c3e5b7d91b04', runtimeCandidateUs as Golden) : null;
    case 'position':
      if (req.id === runtimePositionKr.data.position.position_id) return wrap('ui.runtime_position.v1', 'f1a0c3e5b7d91b03', runtimePositionKr as Golden);
      return req.id === runtimePositionUs.data.position.position_id ? wrap('ui.runtime_position.v1', 'f1a0c3e5b7d91b05', runtimePositionUs as Golden) : null;
    // §18 — 두 시장 모두 골든(`surface_portfolio.rs`: 국장 = 청산 1 · 보유 1, 미장 = 같은 깊이의 빈 장부).
    case 'portfolio':
      return req.market === 'KR'
        ? wrap('ui.runtime_portfolio.v1', 'f1a0c3e5b7d91c01', runtimePortfolioKr as Golden)
        : wrap('ui.runtime_portfolio.v1', 'f1a0c3e5b7d91c02', runtimePortfolioUs as Golden);
    // STR-9 보유 일정 — `surface_holding_events.rs`: 국장 = 보유 1(오늘 실적 추정 · 거래정지) · 미장 = 보유 0(축 미지원·원천 없음).
    case 'holdingEvents':
      return req.market === 'KR'
        ? wrap('ui.runtime_holding_events.v1', 'f1a0c3e5b7d91d01', runtimeHoldingEventsKr as Golden)
        : wrap('ui.runtime_holding_events.v1', 'f1a0c3e5b7d91d02', runtimeHoldingEventsUs as Golden);
    // 정합 5 러너 게이트 미리보기 — 손으로 쓴 견본(`runtimeGates.ts`): 국장 = 거절 1 · 통과 1 · 미리보기 안 됨 1, 미장 = 그 세션에 판정이 기록된 후보 없음(null, 사유).
    case 'gates':
      return req.market === 'KR'
        ? wrap('ui.runtime_gates.v1', 'f1a0c3e5b7d91e03', RUNTIME_GATES.kr as unknown as Golden)
        : wrap('ui.runtime_gates.v1', 'f1a0c3e5b7d91e04', RUNTIME_GATES.us as unknown as Golden);
    // 계좌 손익 — 생산자 골든(`surface_runtime_pnl.rs`): 모의 국장 · 미장(증권사 마감 기록, 빈 날 사유), 실계좌 = 토스 국장 표본(골든에 files 없음 → 빈 목록).
    case 'pnl':
      if (req.account === 'toss') return req.market === 'KR' ? wrap('ui.runtime_pnl.v1', 'f1a0c3e5b7d91f13', { files: [], ...runtimePnlTossKr } as Golden) : null;
      return req.market === 'KR' ? wrap('ui.runtime_pnl.v1', 'f1a0c3e5b7d91f11', runtimePnlKr as Golden) : wrap('ui.runtime_pnl.v1', 'f1a0c3e5b7d91f12', runtimePnlUs as Golden);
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
    // 후보 장부 — 손으로 쓴 견본(`aiSelection.ts`): 국장 = 종목 6행(최종 후보 1 · 관심 1 · 관찰 4), 상세는 최종 후보 1 행만. 미장 = 견본 없음.
    // 종목(`symbol`) · 단계(`stages`) 거름은 서버처럼 행을 거른다(수는 장부 전체의 것 그대로).
    case 'aiSelection': {
      if (req.market !== 'KR') return null;
      const base = structuredClone(AI_SELECTION_KR) as unknown as { data: { rows: { symbol: string | null; instrument_id: string; stage: string }[]; symbol: string | null; stages: string[] | null } };
      base.data.rows = base.data.rows.filter((r) => (!req.symbol || r.symbol === req.symbol || r.instrument_id === req.symbol) && (!req.stages?.length || req.stages.includes(r.stage)));
      if (req.symbol) base.data.symbol = req.symbol;
      if (req.stages?.length) base.data.stages = [...req.stages];
      return wrap('ui.ai_selection.v1', 'f1a0c3e5b7d91f21', base as unknown as Golden);
    }
    case 'aiSelectionDetail':
      return req.market === 'KR' && req.symbol === '018670' && req.setup === 'PB_PULL'
        ? wrap('ui.ai_selection_detail.v1', 'f1a0c3e5b7d91f22', AI_SELECTION_DETAIL_KR as unknown as Golden)
        : null;
    // 자동매매 › 수익 AI 관문 성과 — 손으로 쓴 견본(`aiGateOutcome.ts`): 국장 = 3 · 5세션 측정(표본 적음) · 10세션 대기, 미장 = 측정 작업 기록 없음.
    case 'aiMeasure':
      return req.market === 'KR'
        ? wrap('ui.ai_measure.v1', 'f1a0c3e5b7d91f31', AI_MEASURE_KR as unknown as Golden)
        : wrap('ui.ai_measure.v1', 'f1a0c3e5b7d91f32', AI_MEASURE_US as unknown as Golden);
    // 시스템 › 상태 AI 선정 사용액 — 손으로 쓴 견본: 오늘 $4.12 / $10 · 이번 달 $38.70 / $200 · 국장 마지막 실행 일부만 · 미장 끝난 실행 없음.
    case 'aiSpend':
      return wrap('ui.ai_spend.v1', 'f1a0c3e5b7d91f33', AI_SPEND as unknown as Golden);
    // 자동매매 › 전략 — 생산자 골든(`runtime/strategies/tests.rs`): 11-01 배포 세트(지금 판 13 · 옛 판 13)를 패키지 원본에서 컴파일해
    // 러너처럼 읽고, 국장 로트 6(한 전략의 두 판 · 한 종목을 두 판이 든 경우 · 사람 주문 · 체결 전). 미장 = 견본 없음.
    case 'strategies':
      return req.market === 'KR' ? wrap('ui.strategies.v1', 'f1a0c3e5b7d91f34', strategiesKr as Golden) : null;
  }
}

/** §18 골든을 그대로(테스트가 가드에 통과시킨다). */
export const GOLDEN_REVIEW = {
  portfolioKr: runtimePortfolioKr as Golden,
  portfolioUs: runtimePortfolioUs as Golden,
};

/** STR-9 보유 일정 골든(`surface_holding_events.rs`) — 서비스 중 국장·미장 + 러너가 멈춘 국장(보유 모름). */
export const GOLDEN_HOLDING_EVENTS = {
  kr: runtimeHoldingEventsKr as Golden,
  us: runtimeHoldingEventsUs as Golden,
  krStopped: runtimeHoldingEventsKrStopped as Golden,
};

export const FIXTURE_RUNTIME_SCOPE = `FIXTURE 골든 = 국장 종결 레인 · 후보 ${runtimeCandidateKr.data.candidate.candidate_id} · 포지션 ${runtimePositionKr.data.position.position_id} 한 건씩 · 포트폴리오 두 시장 · 보유 일정 두 시장`;

// ─────────────────────────────── §17 시장 후보 ───────────────────────────────

/**
 * §17 골든(`rust/stock-host/tests/fixtures/discover/golden/` — `surface_discover.rs` 가 stage-1 export 에 단계 4 생산자 열을 더하고
 * 실제 쓰기 경로로 채운 러너 상태 폴더를 함께 읽은 `data`·`files`). 러너 상태 폴더는 `<state>`, 저장소 루트는 `<repo>` 로 바뀌어 있다.
 * 생산자 테스트의 시계는 now_a(2026-09-23T03:02:00Z)다.
 */
const GOLDEN_DISCOVER: Record<'discoverKr' | 'discoverUs' | 'screener', { schema: string; golden: Golden; id: string }> = {
  discoverKr: { schema: 'ui.discover.v1', golden: discoverKr as Golden, id: 'f1a0c3e5b7d91c01' },
  discoverUs: { schema: 'ui.discover.v1', golden: discoverUs as Golden, id: 'f1a0c3e5b7d91c02' },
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
