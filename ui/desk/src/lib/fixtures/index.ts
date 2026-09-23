/**
 * 예제 조회 모델 — 개발 빌드의 `?fixtures=1|a|b` 전용(운영 번들에 들어가지 않는다).
 * 값은 손으로 쓰지 않는다: Rust 생산자 골든(`rust/stock-host/tests/fixtures/legacy/golden/*.json` — 생산자가 테스트 원천으로
 * 실제로 만든 `data`·`files`)을 §14 봉투에 싸서 쓴다. 여기서 채우는 것은 봉투(snapshot_id·generated_at·mtime)와
 * health 의 요청 시점 몫(`ws`·`importer` — server.rs `health()` 가 붙이는 필드)뿐이다. `source.kind = "FIXTURE"`.
 * vitest 도 같은 봉투로 계약 가드와 주의 판정을 돌린다(생산자 출력이 바뀌면 테스트가 먼저 깨진다).
 */
import healthCore from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/health.json';
import stripA from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/index_strip_now_a.json';
import stripB from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/index_strip_now_b.json';
import safetyA from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/safety_now_a.json';
import safetyB from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/safety_now_b.json';
import dictionary from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/symbol_dictionary.json';
import searchSamsung from '../../../../../rust/stock-host/tests/fixtures/legacy/golden/symbol_search_samsung.json';
import type { FixtureVariant, TopicId } from '../data/protocol';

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
