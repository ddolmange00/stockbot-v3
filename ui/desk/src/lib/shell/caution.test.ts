/**
 * 주의 판정(§4.3) — Rust 생산자 골든을 계약 가드에 통과시킨 뒤 판정한다(손으로 쓴 예제 없음).
 * now_a: 생산자가 낸 신호(경보 5 · 표면 스냅샷 DEGRADED · 조치 요청 4) 외의 항목이 없어야 한다(거짓 경보 0).
 * now_b: 표면 스냅샷 STALE 과 DATA_STALE 경보가 나와야 한다.
 */
import { describe, expect, it, vi } from 'vitest';
import { fixtureTopic, healthEnvelope, type ImporterPart } from '../fixtures/index';
import { parseHealth, parseSafety, type HealthEnvelope, type SafetyEnvelope } from '../data/contracts';
import type { FixtureVariant, FetchError, TopicState, WsState } from '../data/protocol';
import { deriveCaution, onBand, type CautionItem } from './caution.svelte';
import { streamDown } from './caution.svelte';

// caution.svelte 는 가져올 때 경보 확인 기록을 브라우저 저장소에서 읽는다 — 노드에는 저장소가 없어 빈 저장소를 준다.
vi.hoisted(() => {
  vi.stubGlobal('localStorage', { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
});

type Loose = Record<string, any>;

const ready = <E>(env: E): TopicState<E> => ({ kind: 'ready', env, receivedAt: 0, checkedAt: 0 });
const safetyRaw = (v: FixtureVariant): Loose => structuredClone(fixtureTopic(v, 'safety')) as Loose;
const safety = (raw: Loose): TopicState<SafetyEnvelope> => ready(parseSafety(raw));
const health = (v: FixtureVariant, importer?: ImporterPart): TopicState<HealthEnvelope> =>
  ready(parseHealth(structuredClone(healthEnvelope(v, importer))));
const WS_OPEN: WsState = {
  status: 'open',
  seq: 1,
  helloMs: 5,
  helloAt: 1,
  lastMessageAt: 1,
  reason: null,
  retryAt: null,
  downSince: null,
  gaps: 0,
  rejected: 0,
};

const keysOf = (raw: Loose, v: FixtureVariant) => deriveCaution(safety(raw), health(v), WS_OPEN, false).items.map((i) => i.key);

describe('생산자 골든 now_a — 거짓 경보 0', () => {
  it('항목 = 경보 4(발생 id, §15 D12) · 스냅샷 DEGRADED · 조치 요청 4(id@since), 그 밖에는 없음', () => {
    const raw = safetyRaw('a');
    const alerts = raw.data.alerts as Loose[];
    expect(alerts.map((a) => a.code)).toEqual([
      'KILL_SWITCH_ON',
      'SECTION_BROKEN:instrument_workspaces',
      'FALLBACK_IN_USE:benchmark_race',
      'FALLBACK_IN_USE:watchlist',
    ]);
    expect(alerts.every((a) => typeof a.id === 'string' && a.id.length > 0)).toBe(true);
    expect(keysOf(raw, 'a')).toEqual([
      ...alerts.map((a) => `alert:${a.id}`),
      'snapshot:DEGRADED',
      'req:kis_key@2026-09-21T00:00:00.000000Z',
      'req:dart_quota@2026-09-19T00:00:00.000000Z',
      'req:krx_mdc:short_balance@2026-09-22T00:00:00.000000Z',
      'req:aaii_terms@2026-09-20T00:00:00.000000Z',
    ]);
  });

  it('[확인] 키 = 발생 id — export 시각(as_of)이 바뀌어도 같은 발생 · 경보가 적힌 때 = onset', () => {
    const raw = safetyRaw('a');
    const first = keysOf(raw, 'a')[0];
    raw.data.alerts[0].as_of = '2026-09-23T03:05:00Z';
    expect(first).toBe(`alert:${raw.data.alerts[0].id}`);
    expect(keysOf(raw, 'a')[0]).toBe(first);
    const item = deriveCaution(safety(raw), health('a'), WS_OPEN, false).items[0];
    expect(item?.since).toBe(raw.data.alerts[0].onset);
  });

  it('발생 id 가 없는 경보(id·onset 이전 생산자)는 code@as_of', () => {
    const raw = safetyRaw('a');
    for (const key of ['id', 'onset', 'onset_basis']) delete raw.data.alerts[0][key];
    expect(keysOf(raw, 'a')[0]).toBe(`alert:${raw.data.alerts[0].code}@${raw.data.alerts[0].as_of}`);
  });

  it('표면 스냅샷이 LIVE 면 스냅샷 항목이 없다(정상 = LIVE 하나)', () => {
    const live = safetyRaw('a');
    Object.assign(live.data.surface_snapshot, { status: 'LIVE', blank_reason: null });
    expect(keysOf(live, 'a').some((k) => k.startsWith('snapshot:'))).toBe(false);
  });

  it('경보·요청·스냅샷이 모두 조용하면 정상(nominal)', () => {
    const calm = safetyRaw('a');
    calm.data.alerts = [];
    calm.data.owner_requests.items = [];
    Object.assign(calm.data.surface_snapshot, { status: 'LIVE', blank_reason: null });
    const view = deriveCaution(safety(calm), health('a'), WS_OPEN, false);
    expect(view.status).toBe('nominal');
    expect(view.items).toEqual([]);
  });
});

describe('생산자 골든 now_b — 기대한 주의', () => {
  it('표면 스냅샷 STALE(사유 포함) · DATA_STALE 경보 · 최상위 사유는 스냅샷 항목이 설명(중복 없음)', () => {
    const raw = safetyRaw('b');
    const view = deriveCaution(safety(raw), health('b'), WS_OPEN, false);
    const snap = view.items.find((i) => i.key === 'snapshot:STALE');
    expect(raw.data.surface_snapshot.blank_reason).toBeTruthy();
    expect(snap?.detail).toBe(raw.data.surface_snapshot.blank_reason);
    const stale = (raw.data.alerts as Loose[]).find((a) => a.code === 'DATA_STALE');
    expect(stale).toBeDefined();
    expect(view.items.some((i) => i.key === `alert:${stale?.id}`)).toBe(true);
    expect(view.items.some((i) => i.key === 'safety:blank')).toBe(false);
    expect(view.status).toBe('caution');
  });
});

describe('값 미상(null)은 정상으로 보이지 않는다', () => {
  it('경로 불일치 — KILL·진입 정지·대기 제어 요청 null + 사유', () => {
    const reason = '경로 불일치 — 생산자 /a/state ≠ 표면 /b/state';
    const mismatch = safetyRaw('a');
    mismatch.data.kill = { active: null, reason: null, blank_reason: reason, source: null, scope: null, accounts: [], other_venues: [] };
    mismatch.data.entry = { paused: null, reason: null, since: null, blank_reason: reason, source: null, scope: null, accounts: [], other_venues: [] };
    mismatch.data.pending_control_requests = null;
    mismatch.data.blank_reason = `pending_control_requests 미상 — ${reason}`;
    const items = deriveCaution(safety(mismatch), health('a'), WS_OPEN, false).items;
    expect(items.filter((i) => i.kind === 'unknown').map((i) => [i.key, i.detail])).toEqual([
      ['null:kill', reason],
      ['null:entry', reason],
      ['null:pending', `pending_control_requests 미상 — ${reason}`],
    ]);
  });

  it('모드·주문 능력 null 과, 다른 항목이 설명하지 못하는 최상위 사유', () => {
    const blank = safetyRaw('a');
    blank.data.mode = null;
    blank.data.order_capability = null;
    blank.data.blank_reason = 'mode·order_capability 미상 — 표면 스냅샷 system 구획에 값이 없다';
    const keys = deriveCaution(safety(blank), health('a'), WS_OPEN, false).items.map((i) => i.key);
    expect(keys).toContain('null:mode');
    expect(keys).toContain('null:order_capability');
    const other = safetyRaw('a');
    other.data.blank_reason = 'order_capability_reason 미상 — 표면 스냅샷 system 구획에 값이 없다';
    const item = deriveCaution(safety(other), health('a'), WS_OPEN, false).items.find((i) => i.key === 'safety:blank');
    expect(item?.detail).toContain('order_capability_reason 미상');
  });

  it('조치 요청 제목 null = "제목 없음 — 사유"', () => {
    const untitled = safetyRaw('a');
    untitled.data.owner_requests.items[0].title = null;
    untitled.data.owner_requests.items[0].id = null;
    untitled.data.owner_requests.blank_reason = '요청 (id 없음) 의 since 없음';
    const item = deriveCaution(safety(untitled), health('a'), WS_OPEN, false).items.find((i) => i.kind === 'request');
    expect(item?.title).toBe('제목 없음 — 요청 (id 없음) 의 since 없음');
    expect(item?.key).toBe('req:#0@2026-09-21T00:00:00.000000Z');
  });
});

describe('표면 서버(ui.health.v1)와 변경 스트림', () => {
  const base = () => safety(safetyRaw('a'));

  it('안전 조회 실패 = "표면 서버에 연결하지 못함" + [다시 시도], 마지막 수신값은 유지', () => {
    const env = parseSafety(safetyRaw('a'));
    const error: FetchError = { kind: 'network', status: null, message: '네트워크 오류 — Failed to fetch', path: '/api/v1/safety', retrying: true };
    const view = deriveCaution({ kind: 'error', env, error, at: 0, retryAt: 1 }, health('a'), WS_OPEN, false);
    expect(view.items[0]).toMatchObject({ key: 'conn:network', title: '표면 서버에 연결하지 못함', retry: 'safety' });
    expect(view.lastKnown).toBe(true);
  });

  it('health 조회 실패 = 한 건 + [다시 시도](재조회 중에도 유지)', () => {
    const error: FetchError = { kind: 'network', status: null, message: '네트워크 오류 — refused', path: '/api/v1/health', retrying: true };
    for (const state of [
      { kind: 'error', env: null, error, at: 0, retryAt: 1 } as TopicState<HealthEnvelope>,
      { kind: 'loading', env: null, since: 0, lastError: error } as TopicState<HealthEnvelope>,
    ]) {
      const item = deriveCaution(base(), state, WS_OPEN, false).items.find((i) => i.kind === 'server');
      expect(item).toMatchObject({ key: 'health:network', retry: 'health' });
    }
  });

  it('임포터 정지 = "데이터 임포터 정지"(서버 사유), 모름 = "상태 미상"', () => {
    const stopped = deriveCaution(
      base(),
      health('a', { alive: false, last_tick_at: '2026-09-23T03:01:00Z', blank_reason: '임포터 멈춤 — 마지막 완료 틱 60초 전' }),
      WS_OPEN,
      false,
    ).items.find((i) => i.kind === 'server');
    expect(stopped).toMatchObject({ key: 'importer:stopped', title: '데이터 임포터 정지', retry: 'health' });
    expect(stopped?.detail).toContain('임포터 멈춤');
    const unknown = deriveCaution(base(), health('a', { alive: null, last_tick_at: null, blank_reason: null }), WS_OPEN, false).items;
    expect(unknown.some((i) => i.key === 'importer:unknown')).toBe(true);
  });

  it('health 를 아직 못 받았으면 서버 항목을 만들지 않는다', () => {
    const items = deriveCaution(base(), { kind: 'loading', env: null, since: 0, lastError: null }, WS_OPEN, false).items;
    expect(items.some((i) => i.kind === 'server')).toBe(false);
  });

  it('스트림이 5초 넘게 붙어 있지 않을 때만 "변경 스트림 끊김"', () => {
    const now = 100_000;
    const closed: WsState = { ...WS_OPEN, status: 'closed', reason: '연결 종료 · code 1006', downSince: now - 6_000 };
    expect(streamDown(closed, now)).toBe(true);
    expect(streamDown({ ...closed, downSince: now - 3_000 }, now)).toBe(false);
    expect(streamDown({ ...WS_OPEN, status: 'disabled', downSince: null }, now)).toBe(false);
    const item = deriveCaution(base(), health('a'), closed, true).items.find((i) => i.kind === 'stream');
    expect(item?.title).toBe('변경 스트림 끊김 — 값이 멈춰 있을 수 있음');
  });
});

describe('주의 띠에 올리는 항목(2026-10-14 D5 가)', () => {
  const item = (kind: CautionItem['kind'], severity: string | null = null): CautionItem => ({ key: kind, kind, title: kind, detail: null, severity, since: null, retry: null });

  it('연결·스트림 끊김 · 화면 데이터 낡음 · 위험 경보만 띠에', () => {
    expect(onBand(item('connection'))).toBe(true);
    expect(onBand(item('stream'))).toBe(true);
    expect(onBand(item('snapshot'))).toBe(true);
    expect(onBand(item('alert', 'critical'))).toBe(true);
  });

  it('정보성·경고 경보 · 서버 건강 세부 · 조치 요청 · 값 미상은 띠 없이 상단 바(같은 목록)', () => {
    expect(onBand(item('alert', 'info'))).toBe(false);
    expect(onBand(item('alert', 'warning'))).toBe(false);
    expect(onBand({ ...item('snapshot'), key: 'snapshot:FALLBACK' })).toBe(false);
    expect(onBand({ ...item('snapshot'), key: 'snapshot:STALE' })).toBe(true);
    expect(onBand(item('server'))).toBe(false);
    expect(onBand(item('request', 'ACTION'))).toBe(false);
    expect(onBand(item('unknown'))).toBe(false);
  });

  it('생산자 골든 now_a 의 항목은 모두 목록에 남는다 — 띠는 고르기만 한다', () => {
    const view = deriveCaution(safety(safetyRaw('a')), health('a'), WS_OPEN, false);
    expect(view.items.filter(onBand).length).toBeLessThanOrEqual(view.items.length);
    expect(view.items.filter((i) => i.kind === 'snapshot').every(onBand)).toBe(true);
  });
});
