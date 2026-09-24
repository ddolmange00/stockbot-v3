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
import reportFactsPage from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/session_report_facts_page.json';
import reportIndex from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/session_report_index.json';
import reportIntradayLatest from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/session_report_intraday_latest.json';
import dictionary from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/symbol_dictionary.json';
import searchSamsung from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/symbol_search_samsung.json';
import type { FactsRequest, FixtureVariant, ReportRequest, TopicId } from '../data/protocol';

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
const GOLDEN_PLACEHOLDERS = new Set(['<book mtime>', '<file size>']);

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
    case 'safety':
      return goldenEnvelope('ui.safety.v1', `f1a0c3e5b7d90${variant}02`, GOLDEN_NOW[variant], GOLDEN_SAFETY[variant]);
    case 'indexStrip':
      return goldenEnvelope('ui.index_strip.v1', `f1a0c3e5b7d90${variant}03`, GOLDEN_NOW[variant], GOLDEN_STRIP[variant]);
    case 'symbolDictionary':
      return goldenEnvelope('ui.symbol_dictionary.v1', 'f1a0c3e5b7d90004', GOLDEN_NOW[variant], dictionary);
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
