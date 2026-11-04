/**
 * §14 계약 가드 · WS 재조회 계획 · 백오프 · 주소 규칙.
 * 입력은 손으로 쓴 예제가 아니라 Rust 생산자 골든(rust/stock-host/tests/fixtures/legacy/golden — fixtures/index.ts 가 봉투만 씌움)이다.
 * 생산자 출력이 계약에서 벗어나면 여기서 먼저 깨진다(거짓 안심 방지).
 */
import { describe, expect, it } from 'vitest';
import { fixtureSearch, fixtureTopic } from '../fixtures/index';
import { ANALYSIS_TABS, PAGES, analysisPath, analysisTop, candidatesPath, portfolioPath, tabPath } from '../nav';
import { normalizePath, parsePath, validStoredPath } from '../router.svelte';
import {
  ContractError,
  INDEX_STRIP_KEYS,
  TAPE_KEYS,
  changeShown,
  parseHealth,
  parseIndexStrip,
  parseSafety,
  parseSymbolDictionary,
  parseSymbolSearch,
  parseWsMessage,
  snapshotLive,
} from './contracts';
import { backoffDelay, isRetryableStatus, mergeTopic, planWsMessage, topicForWs, type FetchError, type FixtureVariant, type TopicState } from './protocol';

// eslint 없는 테스트 전용 느슨한 모양 — 골든 복사본을 고쳐 가드가 거부하는지 본다.
type Loose = Record<string, any>;

/** 골든 봉투의 깊은 복사본(가져온 JSON 원본을 고치지 않게). */
const raw = (v: FixtureVariant, id: Parameters<typeof fixtureTopic>[1]): Loose => structuredClone(fixtureTopic(v, id)) as Loose;

function contractPath(fn: () => unknown): string {
  try {
    fn();
  } catch (e) {
    if (e instanceof ContractError) return e.path;
    throw e;
  }
  throw new Error('ContractError 가 나지 않음');
}

describe('생산자 골든은 §14 가드를 통과한다', () => {
  for (const v of ['a', 'b'] as const) {
    it(`now_${v} — health · safety · index-strip · dictionary · search`, () => {
      expect(parseHealth(raw(v, 'health')).data.service).toBe('stock-surface');
      expect(parseSafety(raw(v, 'safety')).data.mode).toBe('shadow');
      expect(parseIndexStrip(raw(v, 'indexStrip')).data.items.map((i) => i.key)).toEqual([...INDEX_STRIP_KEYS]);
      const dict = parseSymbolDictionary(raw(v, 'symbolDictionary'));
      expect(dict.data.rows.length).toBe(dict.data.universe_count);
      expect(parseSymbolSearch(structuredClone(fixtureSearch(v, '삼성'))).data.results.map((r) => r.code)).toEqual([
        '005930',
        '005935',
        '005930',
        'SAMS',
      ]);
    });
  }

  it('골든 검색은 한 건뿐 — 다른 검색어는 결과 0건 + 사유', () => {
    const miss = parseSymbolSearch(structuredClone(fixtureSearch('a', '없는 검색어')));
    expect(miss.data.results).toEqual([]);
    expect(miss.data.blank_reason).toContain('FIXTURE');
  });
});

describe('공통 봉투', () => {
  it('schema 가 다르면 거부', () => {
    expect(contractPath(() => parseSafety({ ...raw('a', 'safety'), schema: 'ui.safety.v2' }))).toBe('$.schema');
  });

  it('snapshot_id 는 16자리 소문자 hex', () => {
    expect(contractPath(() => parseSafety({ ...raw('a', 'safety'), snapshot_id: 'abc' }))).toBe('$.snapshot_id');
    expect(contractPath(() => parseSafety({ ...raw('a', 'safety'), snapshot_id: 'F1A0C3E5B7D90A02' }))).toBe('$.snapshot_id');
  });

  it('generated_at 과 안쪽 시각 필드는 RFC3339 UTC 만', () => {
    expect(contractPath(() => parseSafety({ ...raw('a', 'safety'), generated_at: '2026-09-23 01:45:46' }))).toBe('$.generated_at');
    expect(contractPath(() => parseSafety({ ...raw('a', 'safety'), generated_at: '2026-09-23T10:45:46+09:00' }))).toBe('$.generated_at');
    const inner = raw('a', 'safety');
    inner.data.runner.last_check_at = '2026-09-23T11:58:00+09:00';
    expect(contractPath(() => parseSafety(inner))).toBe('$.data.runner.last_check_at');
  });

  it('원천 파일 상태 어휘는 OK|MISSING|UNREADABLE|STALE (표면 스냅샷 어휘와 다름)', () => {
    const bad = raw('a', 'safety');
    bad.source.files[0].status = 'LIVE';
    expect(contractPath(() => parseSafety(bad))).toBe('$.source.files[0].status');
  });

  it('계약 밖 필드는 버린다(owner_requests.status 등)', () => {
    const env = parseSafety(raw('a', 'safety'));
    expect('status' in (env.data.owner_requests ?? {})).toBe(false);
  });
});

describe('ui.health.v1', () => {
  it('이름이 적힌 필드와 요청 시점의 임포터를 읽는다', () => {
    const env = parseHealth(raw('a', 'health'));
    expect(env.data.pid).toBe(4242);
    expect(env.data.importer).toEqual({ alive: true, last_tick_at: '2026-09-23T03:02:00Z', blank_reason: null });
  });

  it('importer 키가 없거나 sources 가 배열이 아니면 거부', () => {
    const noImporter = raw('a', 'health');
    delete noImporter.data.importer;
    expect(contractPath(() => parseHealth(noImporter))).toBe('$.data.importer');
    const badSources = raw('a', 'health');
    badSources.data.sources = {};
    expect(contractPath(() => parseHealth(badSources))).toBe('$.data.sources');
  });
});

describe('ui.safety.v1', () => {
  it('null 은 null + 사유 그대로(0·false 로 바꾸지 않음) — now_b 워치독 낡음', () => {
    const runner = parseSafety(raw('b', 'safety')).data.runner;
    expect(runner?.heartbeat_age_sec).toBeNull();
    expect(runner?.watchdog_verdict).toBeNull();
    expect(runner?.blank_reason).toContain('낡음');
    expect(runner?.pid).toBe(28256);
    expect(runner?.last_check_at).toBe('2026-09-23T02:58:00.000000Z');
  });

  it('필드가 빠지면 거부(모르면 null 을 보내야 함)', () => {
    const bad = raw('a', 'safety');
    delete bad.data.order_capability;
    expect(contractPath(() => parseSafety(bad))).toBe('$.data.order_capability');
  });

  it('runner.alive 는 불리언 또는 null', () => {
    const bad = raw('a', 'safety');
    bad.data.runner.alive = 'yes';
    expect(contractPath(() => parseSafety(bad))).toBe('$.data.runner.alive');
  });

  it('pending_control_requests 목록은 건수로 정규화', () => {
    expect(parseSafety(raw('a', 'safety')).data.pending_control_requests).toBe(2);
  });

  it('경보 as_of — 시장 세션은 안전 모델이 아니라 ui.market_session.v1(거래소 달력)', () => {
    const a = parseSafety(raw('a', 'safety')).data;
    expect(a.alerts[0].as_of).toBe('2026-09-23T03:00:00.250000Z');
    expect('market_session' in raw('a', 'safety').data).toBe(false);
  });

  it('§14 가 적은 키(경보 as_of · 최상위 blank_reason · runner.blank_reason)가 빠지면 거부', () => {
    const noAsOf = raw('a', 'safety');
    delete noAsOf.data.alerts[0].as_of;
    expect(contractPath(() => parseSafety(noAsOf))).toBe('$.data.alerts[0].as_of');
    const noBlank = raw('a', 'safety');
    delete noBlank.data.blank_reason;
    expect(contractPath(() => parseSafety(noBlank))).toBe('$.data.blank_reason');
    const noRunnerBlank = raw('a', 'safety');
    delete noRunnerBlank.data.runner.blank_reason;
    expect(contractPath(() => parseSafety(noRunnerBlank))).toBe('$.data.runner.blank_reason');
  });

  it('표면 스냅샷 상태 어휘 = LIVE·FALLBACK·DEGRADED·STALE·OFFLINE·BROKEN, 정상은 LIVE 하나', () => {
    const a = parseSafety(raw('a', 'safety')).data.surface_snapshot;
    expect(a?.status).toBe('DEGRADED');
    expect(snapshotLive(a)).toBe(false);
    const live = raw('a', 'safety');
    live.data.surface_snapshot.status = 'LIVE';
    expect(snapshotLive(parseSafety(live).data.surface_snapshot)).toBe(true);
    const ok = raw('a', 'safety');
    ok.data.surface_snapshot.status = 'OK';
    expect(contractPath(() => parseSafety(ok))).toBe('$.data.surface_snapshot.status');
  });

  it('조치 요청 항목의 id·제목 null 은 항목 단위로 허용', () => {
    const nulls = raw('a', 'safety');
    nulls.data.owner_requests.items[0].id = null;
    nulls.data.owner_requests.items[0].title = null;
    const item = parseSafety(nulls).data.owner_requests?.items[0];
    expect(item).toMatchObject({ id: null, title: null, severity: 'URGENT' });
  });
});

describe('ui.index_strip.v1', () => {
  it('kind·status 어휘 밖은 거부', () => {
    const bad = raw('a', 'indexStrip');
    bad.data.items[0].kind = 'STOCK';
    expect(contractPath(() => parseIndexStrip(bad))).toBe('$.data.items[0].kind');
  });

  it('항목마다 blank_reason·change_basis·trade_date 키가 있어야 한다', () => {
    for (const key of ['blank_reason', 'change_basis', 'trade_date']) {
      const bad = raw('a', 'indexStrip');
      delete bad.data.items[1][key];
      expect(contractPath(() => parseIndexStrip(bad))).toBe(`$.data.items[1].${key}`);
    }
  });

  it('key 는 고유 · §14 항목 10 이 하나라도 없으면 거부 · 테이프 7개는 그 안에', () => {
    const dup = raw('a', 'indexStrip');
    dup.data.items[1].key = dup.data.items[0].key;
    expect(contractPath(() => parseIndexStrip(dup))).toBe('$.data.items[1].key');
    const missing = raw('a', 'indexStrip');
    missing.data.items = missing.data.items.filter((i: Loose) => i.key !== 'KR_FEAR_GREED');
    expect(contractPath(() => parseIndexStrip(missing))).toBe('$.data.items');
    for (const key of TAPE_KEYS) expect(INDEX_STRIP_KEYS).toContain(key);
  });

  it('MISSING 항목의 값은 null 과 사유 그대로(now_a KOSDAQ 일봉 확인 보류)', () => {
    const kosdaq = parseIndexStrip(raw('a', 'indexStrip')).data.items.find((i) => i.key === 'KOSDAQ');
    expect(kosdaq).toMatchObject({ status: 'MISSING', value: null });
    expect(kosdaq?.blank_reason).toContain('일봉으로 확인하지 못함');
    expect(kosdaq?.blank_label).toBe('확인 보류 · 원값 −38.20%');
  });

  // 일봉 종가 항목 = VIX(레이크 KIS 일봉, f7d8e744f) — 지수띠 10칸(722a3dab6) 중 [8].
  it('일봉 종가는 trade_date(달력의 YYYY-MM-DD) + as_of null', () => {
    const daily = raw('a', 'indexStrip');
    Object.assign(daily.data.items[8], { trade_date: '2026-09-22', as_of: null, status: 'CLOSE' });
    expect(parseIndexStrip(daily).data.items[8].trade_date).toBe('2026-09-22');
    for (const wrong of ['2026-9-22', '2026-02-30', '2026-09-22T00:00:00Z']) {
      const bad = raw('a', 'indexStrip');
      bad.data.items[8].trade_date = wrong;
      expect(contractPath(() => parseIndexStrip(bad))).toBe('$.data.items[8].trade_date');
    }
  });

  it('야간선물·perp 는 등락 기준이 있을 때만 등락을 싣는다', () => {
    const items = parseIndexStrip(raw('a', 'indexStrip')).data.items;
    const pick = (key: string) => {
      const it = items.find((i) => i.key === key);
      if (!it) throw new Error(key);
      return it;
    };
    expect(changeShown(pick('KR_NIGHT_FUTURES'))).toBe(true); // 골든: "기준가 대비"
    expect(changeShown(pick('KR200_PERP'))).toBe(false);
    expect(changeShown(pick('KOSPI'))).toBe(true);
    expect(changeShown({ ...pick('KR_NIGHT_FUTURES'), change_basis: null })).toBe(false);
  });

  it('작은 차트 = 서버 점 그대로(골든 now_a: 코스피 = 지수 이력 종가 셋 + 장중 값 LIVE 한 점) · 원천 없는 항목은 null + 사유', () => {
    const items = parseIndexStrip(raw('a', 'indexStrip')).data.items;
    const kospi = items.find((i) => i.key === 'KOSPI')!;
    expect(kospi.spark?.points.map((p) => [p.date, p.value, p.kind])).toEqual([
      ['2026-09-18', 2575.5, 'CLOSE'],
      ['2026-09-19', 2590, 'CLOSE'],
      ['2026-09-22', 2610.4, 'CLOSE'],
      ['2026-09-23', 2650.5, 'LIVE'],
    ]);
    const night = items.find((i) => i.key === 'KR_NIGHT_FUTURES')!;
    expect(night.spark).toBeNull();
    expect(night.spark_blank_reason).toContain('일별 종가 이력을 쌓는 원천이 없어');
  });

  it('작은 차트의 LIVE 점은 맨 끝에만 · 점 종류 어휘 밖은 거부', () => {
    const bad = raw('a', 'indexStrip');
    const pts = bad.data.items[0].spark.points;
    pts.unshift({ ...pts[pts.length - 1] });
    expect(contractPath(() => parseIndexStrip(bad))).toBe('$.data.items[0].spark.points[0].kind');
    const odd = raw('a', 'indexStrip');
    odd.data.items[0].spark.points[0].kind = 'GUESS';
    expect(contractPath(() => parseIndexStrip(odd))).toBe('$.data.items[0].spark.points[0].kind');
  });
});

describe('ui.symbol_dictionary.v1', () => {
  it('columns + rows 를 열 이름으로 읽는다(열 순서가 바뀌어도 같음 · 모르는 열은 버림)', () => {
    const env = parseSymbolDictionary(raw('a', 'symbolDictionary'));
    expect(env.data.rows.find((r) => r.code === 'AAPL')).toEqual({
      code: 'AAPL',
      name: '애플',
      name_en: 'APPLE INC',
      market: 'NASDAQ',
      analysis_market: 'US',
      name_ko: null,
    });
    const reordered = raw('a', 'symbolDictionary');
    const order = [5, 4, 3, 2, 1, 0];
    reordered.data.columns = [...order.map((i) => reordered.data.columns[i]), 'extra'];
    reordered.data.rows = reordered.data.rows.map((row: unknown[]) => [...order.map((i) => row[i]), 'x']);
    const again = parseSymbolDictionary(reordered);
    expect(again.data.rows).toEqual(env.data.rows);
    expect('extra' in again.data.rows[0]).toBe(false);
  });

  it('열이 빠지거나 행 칸 수가 다르거나 code 가 null 이면 거부', () => {
    const noCol = raw('a', 'symbolDictionary');
    noCol.data.columns = noCol.data.columns.filter((c: string) => c !== 'analysis_market');
    expect(contractPath(() => parseSymbolDictionary(noCol))).toBe('$.data.columns');
    const shortRow = raw('a', 'symbolDictionary');
    shortRow.data.rows[0] = shortRow.data.rows[0].slice(0, 5);
    expect(contractPath(() => parseSymbolDictionary(shortRow))).toBe('$.data.rows[0]');
    const badCode = raw('a', 'symbolDictionary');
    badCode.data.rows[1][0] = null;
    expect(contractPath(() => parseSymbolDictionary(badCode))).toBe('$.data.rows[1].code');
  });
});

describe('/ws/v1 메시지 · 주제(§14: safety · index_strip · symbols)', () => {
  it('hello(topics 목록은 버림) · invalidate 를 읽는다', () => {
    expect(parseWsMessage({ type: 'hello', seq: 7, topics: ['safety', 'index_strip', 'symbols'] })).toEqual({ type: 'hello', seq: 7 });
    expect(parseWsMessage({ type: 'invalidate', topic: 'safety', snapshot_id: 'f1a0c3e5b7d90a02', seq: 8 })).toEqual({
      type: 'invalidate',
      topic: 'safety',
      snapshot_id: 'f1a0c3e5b7d90a02',
      seq: 8,
    });
  });

  it('모르는 type·음수 seq 는 거부', () => {
    expect(contractPath(() => parseWsMessage({ type: 'patch', seq: 1 }))).toBe('$.type');
    expect(contractPath(() => parseWsMessage({ type: 'hello', seq: -1 }))).toBe('$.seq');
  });

  it('생산자 topic → 주제(symbols = 사전), 스키마 이름은 주제가 아니다', () => {
    expect(topicForWs('safety')).toBe('safety');
    expect(topicForWs('index_strip')).toBe('indexStrip');
    expect(topicForWs('symbols')).toBe('symbolDictionary');
    expect(topicForWs('ui.safety.v1')).toBeNull();
    expect(topicForWs('health')).toBeNull();
  });
});

describe('WS 재조회 계획', () => {
  const none = () => null;

  it('hello = 전 주제 재검증', () => {
    expect(planWsMessage(null, { type: 'hello', seq: 3 }, none)).toEqual({ refetch: 'all', seq: 3, reason: 'hello' });
  });

  it('이어지는 seq 는 그 주제만(symbols = 사전)', () => {
    expect(planWsMessage(3, { type: 'invalidate', topic: 'safety', snapshot_id: 'a'.repeat(16), seq: 4 }, none)).toEqual({
      refetch: 'one',
      topic: 'safety',
      seq: 4,
    });
    expect(planWsMessage(4, { type: 'invalidate', topic: 'symbols', snapshot_id: 'a'.repeat(16), seq: 5 }, none)).toEqual({
      refetch: 'one',
      topic: 'symbolDictionary',
      seq: 5,
    });
  });

  it('seq 가 건너뛰면 전 주제 재조회', () => {
    const plan = planWsMessage(3, { type: 'invalidate', topic: 'safety', snapshot_id: 'a'.repeat(16), seq: 6 }, none);
    expect(plan).toEqual({ refetch: 'all', seq: 6, reason: 'gap' });
  });

  it('이미 같은 snapshot 이면 생략', () => {
    const same = planWsMessage(
      3,
      { type: 'invalidate', topic: 'index_strip', snapshot_id: 'b'.repeat(16), seq: 4 },
      (t) => (t === 'indexStrip' ? 'b'.repeat(16) : null),
    );
    expect(same).toEqual({ refetch: 'none', seq: 4 });
  });

  it('모르는 topic 은 전 주제 재조회', () => {
    const plan = planWsMessage(3, { type: 'invalidate', topic: 'ui.safety.v1', snapshot_id: 'c'.repeat(16), seq: 4 }, none);
    expect(plan).toEqual({ refetch: 'all', seq: 4, reason: 'unknown-topic' });
  });

  it('받지 않기로 한 서버 주제(지난 세션 리포트 색인)는 아무것도 다시 받지 않는다(seq 만 넘긴다)', () => {
    expect(topicForWs('session_reports')).toBeNull();
    expect(planWsMessage(3, { type: 'invalidate', topic: 'session_reports', snapshot_id: 'd'.repeat(16), seq: 4 }, none)).toEqual({ refetch: 'none', seq: 4 });
    // seq 가 건너뛰면 그 주제여도 전 주제 재조회(놓친 다른 알림을 메운다)
    expect(planWsMessage(3, { type: 'invalidate', topic: 'session_reports', snapshot_id: 'd'.repeat(16), seq: 5 }, none)).toEqual({ refetch: 'all', seq: 5, reason: 'gap' });
  });

  it('후보 전체 보기 주제(candidates_full)는 받지 않는다 — 알림마다 전 주제 재조회로 번지지 않는다(O-29)', () => {
    expect(topicForWs('candidates_full')).toBeNull();
    expect(planWsMessage(3, { type: 'invalidate', topic: 'candidates_full', snapshot_id: 'e'.repeat(16), seq: 4 }, none)).toEqual({ refetch: 'none', seq: 4 });
    expect(topicForWs('candidates_top5')).toBe('candidates');
  });
});

describe('재시도 규칙', () => {
  it('404 와 그 밖의 4xx 는 재시도하지 않는다', () => {
    expect(isRetryableStatus(404)).toBe(false);
    expect(isRetryableStatus(400)).toBe(false);
    expect(isRetryableStatus(503)).toBe(true);
    expect(isRetryableStatus(429)).toBe(true);
  });

  it('지수 백오프 1s → 30s 상한(±20%)', () => {
    expect(backoffDelay(1, () => 0.5)).toBe(1000);
    expect(backoffDelay(2, () => 0.5)).toBe(2000);
    expect(backoffDelay(6, () => 0.5)).toBe(30000);
    expect(backoffDelay(20, () => 1)).toBe(36000);
    expect(backoffDelay(1, () => 0)).toBe(800);
  });
});

describe('주소 규칙(§3)', () => {
  const memory = { lastPath: null, lastAnalysis: null };
  const route = (p: string) => {
    const r = parsePath(p, memory);
    if (!('route' in r)) throw new Error(`redirect ${r.redirect}`);
    return r.route;
  };

  it('nav.ts 는 5 페이지 · 서브탭 17 개(2026-10-21 정보구조 v2 — 브리핑 6(흐름·회전은 시장 지도의 흐름 보기, FIX-1021 B3 · 파생 = DESK-1101 §5-1 · 관계망은 2026-11-03 시장 지도 안) · 자동매매 4(수익 = 정민님 2026-10-27 시안 V2 · 전략 = DESK-1101 §5-7) · 종목 3 · 시스템 4 · 자료실 1, 복기·검증 · 계약 공백은 FIX-1025 E8 로 지움)이고 모두 주소로 열린다', () => {
    expect(PAGES.map((p) => p.id)).toEqual(['brief', 'auto', 'stock', 'system', 'library']);
    expect(PAGES.map((p) => p.key)).toEqual(['1', '2', '3', '4', '5']);
    expect(PAGES.map((p) => p.tabs.length)).toEqual([6, 4, 3, 3, 1]);
    // 파생 = DESK-1101 §5-1(2026-11-01) — 옵션 · 야간선물 · VKOSPI 를 매크로에서 옮김.
    expect(PAGES.find((p) => p.id === 'brief')?.tabs.map((t) => t.label)).toEqual(['오늘', '시장 지도', '파생', '매크로', '캘린더', '이벤트']);
    expect(parsePath('/brief/deriv', memory)).toEqual({ route: { kind: 'page', page: 'brief', tab: 'deriv', market: null, symbol: null } });
    expect(PAGES.find((p) => p.id === 'auto')?.tabs.map((t) => t.label)).toEqual(['후보', '포트폴리오', '수익', '전략']);
    // 지운 탭의 저장된 옛 주소는 남은 자리로.
    expect(parsePath('/auto/review', memory)).toEqual({ redirect: '/auto/candidates' });
    // 셋업 → 후보(DESK-1101 §5-1, 2026-11-01).
    expect(parsePath('/auto/setups', memory)).toEqual({ redirect: '/auto/candidates' });
    expect(parsePath('/system/gaps', memory)).toEqual({ redirect: '/system/status' });
    expect(parsePath('/system/data', memory)).toEqual({ redirect: '/system/status' });
    // 2026-10-26 정민님: 종목 발굴 → 꿀종목(회사 등급 S 목록, 주소 id screener 그대로).
    expect(PAGES.find((p) => p.id === 'stock')?.tabs.map((t) => t.label)).toEqual(['종목분석', '관심종목', '꿀종목']);
    for (const p of PAGES) {
      for (const t of p.tabs) {
        const r = parsePath(tabPath(p.id, t.id), memory);
        const resolved = 'route' in r ? r : parsePath(r.redirect, memory);
        expect('route' in resolved && resolved.route.kind === 'page' && resolved.route.page === p.id).toBe(true);
        // 종목분석 서브탭 = `/analysis`(마지막 종목, 없으면 고르기 화면 — 주소 칸은 차트)
        if ('route' in resolved && resolved.route.kind === 'page') expect(resolved.route.tab).toBe(p.id === 'stock' && t.id === 'analysis' ? 'chart' : t.id);
      }
    }
  });

  it('종목분석 주소 칸 = 차트 · 호가·체결 · 종목정보 절(v2 고정 탭)', () => {
    expect(ANALYSIS_TABS.map((t) => t.label)).toEqual(['차트', '호가·체결', '종목정보']);
    for (const tab of ['chart', 'book', 'summary', 'fundamentals', 'business', 'fund', 'ownership', 'sector', 'news', 'evidence']) {
      expect(route(`/analysis/KR/005930/${tab}`)).toEqual({ kind: 'page', page: 'stock', tab, market: 'KR', symbol: '005930' });
    }
    expect(analysisTop('chart')).toBe('chart');
    expect(analysisTop('book')).toBe('book');
    expect(analysisTop('fundamentals')).toBe('info');
    expect(analysisPath('KR', '005930')).toBe('/analysis/KR/005930/chart');
    expect(analysisPath('KR', '005930', 'info')).toBe('/analysis/KR/005930/summary');
    expect(route('/stock/watch')).toEqual({ kind: 'page', page: 'stock', tab: 'watch', market: null, symbol: null });
    expect(route('/stock/screener')).toEqual({ kind: 'page', page: 'stock', tab: 'screener', market: null, symbol: null });
    expect(parsePath('/stock', memory)).toEqual({ redirect: '/analysis' });
    expect(parsePath('/stock/analysis', memory)).toEqual({ redirect: '/analysis' });
    expect(route('/stock/nope').kind).toBe('notfound');
  });

  it('기본 서브탭 이동', () => {
    expect(parsePath('/', memory)).toEqual({ redirect: '/brief' });
    expect(parsePath('/auto', memory)).toEqual({ redirect: '/auto/candidates' });
    expect(parsePath('/brief/today', memory)).toEqual({ redirect: '/brief' });
    expect(parsePath('/library/library', memory)).toEqual({ redirect: '/library' });
    expect(route('/library')).toMatchObject({ kind: 'page', page: 'library', tab: 'library' });
    expect(parsePath('/analysis/US/NVDA', memory)).toEqual({ redirect: '/analysis/US/NVDA/chart' });
    expect(candidatesPath('KR')).toBe('/auto/candidates?m=kr');
    expect(candidatesPath()).toBe('/auto/candidates');
    expect(portfolioPath('paper')).toBe('/auto/portfolio');
    expect(portfolioPath('toss', 'fills')).toBe('/auto/portfolio?a=toss&t=fills');
  });

  it('v2 전 주소는 새 자리로 넘긴다(옛 링크 · 북마크 · 저장된 마지막 주소 — 2026-10-21 정보구조 v2)', () => {
    const moved: [string, string][] = [
      // 시장 후보 → 자동매매 · 후보(옛 셋업) / 종목 · 관심종목 · 꿀종목(옛 종목 발굴)
      ['/discover', '/auto/candidates'],
      ['/discover/setups', '/auto/candidates'],
      ['/discover/candidates', '/auto/candidates'],
      ['/discover/candidates/', '/auto/candidates'],
      ['/discover/botwatch', '/auto/candidates'],
      ['/discover/watch', '/stock/watch'],
      ['/discover/screener', '/stock/screener'],
      // 계좌 → 자동매매 · 포트폴리오 · 실계좌
      ['/account', '/auto/portfolio?a=toss'],
      ['/account/holdings', '/auto/portfolio?a=toss'],
      ['/account/fills', '/auto/portfolio?a=toss&t=fills'],
      ['/account/plan', '/auto/portfolio?a=toss&t=plan'],
      // 자동매매 옛 탭
      ['/auto/kr', '/auto/candidates?m=kr'],
      ['/auto/us', '/auto/candidates?m=us'],
      ['/auto/paper', '/auto/portfolio'],
      // 지도·자료실 → 브리핑 · 자료실
      ['/atlas', '/brief/map'],
      ['/atlas/map', '/brief/map'],
      ['/atlas/map/KR', '/brief/map/KR?view=flow'],
      // 흐름·회전 탭 → 시장 지도 › 흐름(2026-10-21)
      ['/brief/flow', '/brief/map?view=flow'],
      ['/brief/flow/US', '/brief/map/US?view=flow'],
      // 관계망 탭 → 시장 지도 안 관계망(2026-11-03)
      ['/atlas/graph', '/brief/map?focus='],
      ['/brief/graph', '/brief/map?focus='],
      ['/atlas/knowledge', '/library'],
      ['/atlas/library', '/library'],
      // 세션 리포트 → 브리핑 · 오늘
      ['/brief/reports', '/brief'],
      // 종목 머리 → 차트 탭
      ['/analysis/KR/005930/overview', '/analysis/KR/005930/chart'],
    ];
    for (const [from, to] of moved) expect(parsePath(from, memory)).toEqual({ redirect: to });
    // 넘긴 곳은 모두 화면으로 열린다
    for (const [, to] of moved) {
      const r = parsePath(to.split('?')[0], memory);
      const resolved = 'route' in r ? r : parsePath(r.redirect, memory);
      expect('route' in resolved && resolved.route.kind === 'page').toBe(true);
    }
    expect(parsePath('/discover/nope', memory)).toEqual({ route: { kind: 'notfound', path: '/discover/nope' } });
    expect(parsePath('/account/nope', memory)).toEqual({ route: { kind: 'notfound', path: '/account/nope' } });
    // 저장된 마지막 주소가 옛 주소면 그 주소로(다음 해석이 새 자리로 넘긴다)
    expect(parsePath('/', { lastPath: '/discover/botwatch', lastAnalysis: null })).toEqual({ redirect: '/discover/botwatch' });
    expect(route('/auto/candidates')).toMatchObject({ page: 'auto', tab: 'candidates' });
    expect(route('/auto/portfolio')).toMatchObject({ page: 'auto', tab: 'portfolio' });
  });

  it('개편 전 종목분석 탭 주소는 옮겨 간 칸으로 한 번에 넘긴다(2026-10-14 탭 · 2026-10-19 16 절 · 2026-10-21 v2)', () => {
    expect(parsePath('/analysis/KR/005930/financials', memory)).toEqual({ redirect: '/analysis/KR/005930/fundamentals' });
    expect(parsePath('/analysis/KR/005930/consensus', memory)).toEqual({ redirect: '/analysis/KR/005930/fundamentals' });
    expect(parsePath('/analysis/KR/005930/flow', memory)).toEqual({ redirect: '/analysis/KR/005930/ownership' });
    expect(parsePath('/analysis/US/BRK.B/relations', memory)).toEqual({ redirect: '/analysis/US/BRK.B/business' });
    expect(parsePath('/analysis/US/NVDA/scenarios', memory)).toEqual({ redirect: '/analysis/US/NVDA/summary' });
    expect(parsePath('/analysis/US/NVDA/bot', memory)).toEqual({ redirect: '/analysis/US/NVDA/summary' });
    expect(parsePath('/analysis/US/NVDA/info', memory)).toEqual({ redirect: '/analysis/US/NVDA/summary' });
    expect(analysisPath('KR', '005930', 'financials')).toBe('/analysis/KR/005930/fundamentals');
    expect(analysisPath('KR', '005930', 'overview')).toBe('/analysis/KR/005930/chart');
    expect(parsePath('/analysis', { lastPath: null, lastAnalysis: '/analysis/KR/005930/flow' })).toEqual({ redirect: '/analysis/KR/005930/ownership' });
    expect(parsePath('/analysis', { lastPath: null, lastAnalysis: '/analysis/KR/005930/overview' })).toEqual({ redirect: '/analysis/KR/005930/chart' });
    const moved: [string, string][] = [
      ['cover', 'summary'],
      ['earnings', 'fundamentals'],
      ['statements', 'fundamentals'],
      ['valuation', 'fundamentals'],
      ['market', 'ownership'],
      ['shareholder', 'ownership'],
      ['dilution', 'ownership'],
      ['calendar', 'news'],
      ['risks', 'news'],
    ];
    for (const [from, to] of moved) expect(parsePath(`/analysis/KR/005930/${from}`, memory)).toEqual({ redirect: `/analysis/KR/005930/${to}` });
    expect(route('/analysis/KR/005930/evidence')).toMatchObject({ kind: 'page', page: 'stock', tab: 'evidence' });
    expect(route('/analysis/KR/005930/chart')).toMatchObject({ kind: 'page', page: 'stock', tab: 'chart' });
    expect(route('/analysis/KR/005930/nope').kind).toBe('notfound');
  });

  it('종목 없는 종목분석과 없는 주소', () => {
    expect(route('/analysis')).toEqual({ kind: 'page', page: 'stock', tab: 'chart', market: null, symbol: null });
    expect(route('/auto/xx').kind).toBe('notfound');
    expect(route('/nope').kind).toBe('notfound');
  });

  it('겹 슬래시는 정규화한다(//brief 가 다른 출처 주소가 되지 않게)', () => {
    expect(normalizePath('//brief')).toBe('/brief');
    expect(normalizePath('/auto//kr')).toBe('/auto/kr');
    expect(normalizePath('//evil.example/x')).toBe('/evil.example/x');
    expect(route('//brief')).toMatchObject({ kind: 'page', page: 'brief', tab: 'today' });
    expect(route('/auto//portfolio')).toMatchObject({ kind: 'page', page: 'auto', tab: 'portfolio' });
  });

  it('저장된 마지막 주소는 검증한 뒤에만 쓴다', () => {
    expect(parsePath('/', { lastPath: '/system/logs', lastAnalysis: null })).toEqual({ redirect: '/system/logs' });
    for (const bad of ['/nope', '//evil.example', 'javascript:alert(1)', 'brief', '/a b', '/x?y']) {
      expect(parsePath('/', { lastPath: bad, lastAnalysis: null })).toEqual({ redirect: '/brief' });
    }
    expect(validStoredPath('/analysis/US/BRK.B/overview')).toBe('/analysis/US/BRK.B/overview');
    expect(validStoredPath('//evil.example')).toBeNull();
    expect(parsePath('/analysis', { lastPath: null, lastAnalysis: '//evil.example/x' })).toEqual({
      route: { kind: 'page', page: 'stock', tab: 'chart', market: null, symbol: null },
    });
  });
});

describe('Worker → 메인 주제 상태(봉투는 새 값일 때만 전송)', () => {
  const env = { snapshot_id: 'a'.repeat(16) };
  const ready: TopicState<typeof env> = { kind: 'ready', env, receivedAt: 1, checkedAt: 1 };
  const error: FetchError = { kind: 'timeout', status: null, message: '제한 시간 10초 초과 — 응답 없음', path: '/api/v1/briefing', retrying: true };

  it('받는 중·실패·304 는 봉투 없이 와도 마지막 봉투를 그대로 둔다', () => {
    expect(mergeTopic(ready, { kind: 'loading', since: 2, lastError: null })).toEqual({ kind: 'loading', env, since: 2, lastError: null });
    expect(mergeTopic(ready, { kind: 'error', error, at: 3, retryAt: 4 })).toEqual({ kind: 'error', env, error, at: 3, retryAt: 4 });
    expect(mergeTopic(ready, { kind: 'fresh', checkedAt: 5 })).toEqual({ kind: 'ready', env, receivedAt: 1, checkedAt: 5 });
  });

  it('실패 뒤 다시 받는 중에도 직전 실패를 들고 있다(오류 줄이 재시도마다 깜빡이지 않게)', () => {
    const failed = mergeTopic(ready, { kind: 'error', error, at: 3, retryAt: 4 });
    const retrying = mergeTopic(failed, { kind: 'loading', since: 4, lastError: error });
    expect(retrying).toMatchObject({ kind: 'loading', env, lastError: error });
  });

  it('새 값은 봉투째 바뀌고, 값이 없던 주제의 304 는 상태를 바꾸지 않는다', () => {
    const next = { snapshot_id: 'b'.repeat(16) };
    expect(mergeTopic(ready, { kind: 'ready', env: next, receivedAt: 6, checkedAt: 6 })).toEqual({ kind: 'ready', env: next, receivedAt: 6, checkedAt: 6 });
    const idle: TopicState<typeof env> = { kind: 'idle', env: null };
    expect(mergeTopic(idle, { kind: 'fresh', checkedAt: 7 })).toBe(idle);
  });

  it('후보 topic 은 top5 로 나뉜 이름(candidates_top5)', () => {
    expect(topicForWs('candidates_top5')).toBe('candidates');
    expect(topicForWs('candidates')).toBeNull();
  });
});
