/** 시스템 › 상태판(FIX-1025 E14) — 프로세스 · 마지막 자료 시각 · 배치 작업 줄은 서버 값 그대로, 글에 코드 없음. */
import { describe, expect, it, vi } from 'vitest';
import { fixtureTopic } from '../../fixtures/index';
import { parseDataHealth } from '../../data/stage6';
import type { RuntimeHealthData } from '../../data/runtime';
import type { DataHealthData, JobsBlock } from '../../data/stage6';
import { age, boardSummary, jobRows, ledgerFacts, processRows, serviceFacts, span, timeRows, uptime } from './status';

vi.hoisted(() => {
  vi.stubGlobal('localStorage', { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
});

const NOW = Date.parse('2026-10-19T09:45:47Z');

function svc(service: string, extra: Record<string, unknown> = {}) {
  return {
    state_dir: 's',
    service,
    file: service.toLowerCase(),
    status: 'OK',
    supervisor: { pid: 1, running: true, restarts: 0, started_at: null, last_snapshot_at: null, observed_at: null, health_stale: false, exit_code: null, fault: null },
    lifecycle_state: 'READY',
    lifecycle_state_blank_reason: null,
    fenced: null,
    fault: null,
    execution_connected: null,
    broker_truth_healthy: null,
    broker_write_capable: null,
    new_risk_blocked: null,
    dirty_restart: null,
    host_safety_verified: null,
    release_identity: null,
    missing: null,
    unacked_frames: null,
    clock: null,
    driver_stall: null,
    exits_held: null,
    adopted: null,
    unavailable_code: null,
    blank_reason: null,
    ...extra,
  };
}

function health(): RuntimeHealthData {
  return {
    supervisors: [{ state_dir: 's', status: 'OK', phase: 'SERVING', pid: 24052, started_at: '2026-10-19T07:13:37Z', observed_at: null, health_stale_after_ms: 15000, legacy_daemon_detected: false, legacy_autostart_detected: false, legacy_scan_incomplete: false, services: null, fault: null, blank_reason: null }],
    heartbeats: [{ state_dir: 's', writer: 'STOCK_RUNTIME', pid: 8948, sequence: 8073, execution_mode: 'SHADOW', phase: 'READY', sent_at: '2026-10-19T09:45:46Z', age_sec: 0.5, status: 'LIVE', blank_reason: null }],
    leases: [{ state_dir: 's', db: 'runtime.sqlite', writer: 'STOCK_RUNTIME', pid: 8948, acquired_at: null, heartbeat_at: '2026-10-19T09:45:46Z' }],
    generations: [
      { state_dir: 's', db: 'runtime.sqlite', generation: 28, expected_generation: 28, status: 'OK', blank_reason: null },
      { state_dir: 's', db: 'execution.sqlite', generation: 9, expected_generation: 9, status: 'OK', blank_reason: null },
    ],
    services: [
      svc('STOCK_RUNTIME', { execution_connected: true, broker_truth_healthy: true, new_risk_blocked: true, host_safety_verified: true, clock: { status: 'SKEWED', healthy: false, offset_ns: -600, skew_budget_ns: 1e9, sync_fault: null } }),
      svc('STOCK_EXECD'),
      svc('STOCK_STREAM', { lifecycle_state: 'STARTING' }),
      svc('STOCK_SURFACE', { supervisor: null }),
    ],
    alerts: [],
    packages: { active_revision: 1, members: [], blank_reason: null },
    gaps: [],
  } as unknown as RuntimeHealthData;
}

const data = {
  lake: { markets: { KR: { status: 'OK', committed_at: '2026-10-19T09:45:31Z', latest_date: '2026-10-19', blank_reason: null }, US: { status: 'MISSING', committed_at: null, latest_date: null, blank_reason: '파티션 없음' } } },
  ingest: {
    markets: {
      KR: { started_at: '2026-10-19T07:00:00Z', finished_at: '2026-10-19T07:04:00Z', exit: 0, unfinished: false, blank_reason: null },
      US: { started_at: '2026-10-19T09:00:00Z', finished_at: null, exit: null, unfinished: true, blank_reason: null },
    },
  },
} as unknown as DataHealthData;

const CODE = /STOCK_|stockctl|PID|exited|Some\(|\.json|job_run/;

function job(file: string, extra: Record<string, unknown>) {
  return { state_dir: 's', file, status: 'OK', task: `STOCK Data ${file}`, label: null, state: 'SUCCEEDED', started_at: '2026-10-19T07:00:00Z', finished_at: '2026-10-19T07:03:12Z', finished_at_blank_reason: null, exit_code: 0, blank_reason: null, ...extra };
}

describe('프로세스 표', () => {
  it('감독기 줄 뒤에 자식 줄 — 가동 · 감독기 값 없음은 회색 · 맡았는데 줄 없는 자식은 "상태 기록 없음"', () => {
    const h = health();
    h.supervisors[0].services = ['STOCK_RUNTIME', 'STOCK_BROKER_VIEW'];
    const rows = processRows(h);
    expect(rows.map((r) => [r.name, r.state, r.tone])).toEqual([
      ['감독기', '가동', 'ok'],
      ['러너', '가동', 'ok'],
      ['집행기', '가동', 'ok'],
      ['시세 수집기', '가동', 'ok'],
      ['데스크 서버', '실행 값 없음', 'muted'],
      ['증권사 조회기', '상태 기록 없음', 'muted'],
    ]);
    for (const r of rows) expect(`${r.name} ${r.state} ${r.note ?? ''}`).not.toMatch(CODE);
  });

  it('재시작 한도에 닿아 멈춘 수집기 = 멈춤(crit) · 한국어 사실 · 요약에 이름', () => {
    const h = health();
    const s = h.services.find((x) => x.service === 'STOCK_STREAM')!;
    s.supervisor = { ...s.supervisor!, running: false, restarts: 10, fault: 'STOCK_STREAM exited with code Some(1) after 10 restart(s); limit is 10' };
    const rows = processRows(h);
    const row = rows.find((r) => r.name === '시세 수집기')!;
    expect(row).toMatchObject({ state: '멈춤', tone: 'crit', restarts: 10, note: '재시작 10회 — 한도 10회에 닿아 감독기가 더 띄우지 않음' });
    const sum = boardSummary(rows, []);
    expect(sum.down).toEqual(['시세 수집기 멈춤']);
    expect(sum.total).toBe(4);
    expect(sum.up).toBe(3);
  });

  it('응답 기록 멈춤은 주의(warn)', () => {
    const h = health();
    h.services[1].supervisor = { ...h.services[1].supervisor!, health_stale: true };
    expect(processRows(h).find((r) => r.name === '집행기')).toMatchObject({ state: '응답 기록 멈춤', tone: 'warn' });
  });
});

describe('마지막 자료 시각', () => {
  it('맥박 · 시장별 일봉 저장(시각만, 색 없음) · 일봉 적재 작업(종료 코드)', () => {
    const rows = timeRows(health(), data);
    const by = (k: string) => rows.find((r) => r.key === k)!;
    expect(by('hb:s')).toMatchObject({ name: '러너 맥박', tone: 'ok', at: '2026-10-19T09:45:46Z' });
    expect(by('lake:KR')).toMatchObject({ tone: 'info', note: '마지막 거래일 2026-10-19' });
    expect(by('lake:US')).toMatchObject({ tone: 'warn', at: null, note: '파티션 없음' });
    expect(by('ingest:KR')).toMatchObject({ tone: 'ok', at: '2026-10-19T07:04:00Z', note: '정상 끝남' });
    expect(by('ingest:US')).toMatchObject({ tone: 'warn', note: '시작 뒤 끝난 기록 없음' });
  });

  it('자료 상태 모델을 못 받았으면 그렇다고(빈 칸 아님)', () => {
    const rows = timeRows(health(), null);
    expect(rows.filter((r) => r.key.startsWith('lake:')).every((r) => r.note === '자료 상태를 아직 받지 못함')).toBe(true);
  });
});

describe('배치 작업', () => {
  it('실패 · 읽지 못한 기록이 먼저 · 이름은 생산자 한국어 · 파일 이름은 보이지 않음', () => {
    const jobs = {
      dirs: [{ state_dir: 's', status: 'OK', blank_reason: null }],
      rows: [
        job('a.json', { label: '데스크 자료 수집' }),
        job('b.json', { label: '데스크 구획 갱신', state: 'RUNNING', finished_at: null, exit_code: null, finished_at_blank_reason: '아직 끝난 기록 없음' }),
        job('c.json', { label: '국장 일봉 적재', state: 'FAILED', exit_code: 2 }),
        job('d.json', { status: 'UNREADABLE', task: null, state: null, started_at: null, finished_at: null, exit_code: null, blank_reason: '작업 기록을 읽지 못함 — 글 형식이 깨짐' }),
      ],
      blank_reason: null,
    } as unknown as JobsBlock;
    const rows = jobRows(jobs);
    expect(rows.map((r) => [r.name, r.state, r.tone])).toEqual([
      ['국장 일봉 적재', '실패 — 종료 코드 2', 'crit'],
      ['읽지 못한 작업 기록 1', '기록을 읽지 못함', 'warn'],
      ['데스크 구획 갱신', '실행 중', 'muted'],
      ['데스크 자료 수집', '정상 끝남', 'ok'],
    ]);
    expect(rows[3].took).toBe('3분 12초');
    expect(rows[1].note).toBe('작업 기록을 읽지 못함 — 글 형식이 깨짐 · 기록 파일 d');
    for (const r of rows) expect(`${r.name} ${r.state} ${r.note ?? ''}`).not.toMatch(CODE);
    const sum = boardSummary([], rows);
    expect([sum.jobsFailed, sum.jobsBroken]).toEqual([1, 1]);
  });
});

describe('배치 작업 — Rust 생산자 골든', () => {
  it('작업 기록 셋(깨짐 · 실행 중 · 정상)이 가드를 지나 그대로 줄이 된다', () => {
    const jobs = parseDataHealth(fixtureTopic('a', 'systemData')).data.jobs!;
    expect(jobs.dirs.map((d) => d.status)).toEqual(['OK']);
    expect(jobRows(jobs).map((r) => [r.name, r.state])).toEqual([
      ['읽지 못한 작업 기록 1', '기록을 읽지 못함'],
      ['데스크 구획 갱신', '실행 중'],
      ['국장 일봉 적재', '정상 끝남'],
    ]);
    expect(jobRows(jobs)[0].note).toContain('기록 파일 STOCK Data broken');
  });
});

describe('시각 글', () => {
  it('나이 · 가동 시간 · 걸린 시간', () => {
    expect(age('2026-10-19T09:45:46.5Z', NOW)).toBe('0.5초');
    expect(age(null, NOW)).toBeNull();
    expect(age('2026-10-18T09:45:46Z', NOW)).toBe('24시간');
    expect(age('2026-10-17T09:46:46Z', NOW)).toBe('47시간');
    expect(age('2023-11-15T06:13:20Z', NOW)).toBe('1069일');
    expect(uptime('2026-10-19T07:13:37Z', NOW)).toBe('2시간 32분');
    expect(uptime('2026-10-19T09:00:00Z', NOW)).toBe('45분');
    expect(uptime('2026-10-17T07:13:37Z', NOW)).toBe('2일 2시간');
    expect(span('2026-10-19T07:00:00Z', '2026-10-19T08:04:00Z')).toBe('1시간 4분');
    expect(span('2026-10-19T07:00:00Z', null)).toBeNull();
  });
});

describe('안전 상태 · 장부', () => {
  it('값이 있는 칸만 한국어 사실로 — 칸을 적지 않는 자식의 집행기 연결 아니오는 빼고, 시계 오차는 정수 ms', () => {
    const h = health();
    const runner = serviceFacts(h.services[0]);
    expect(runner.map((f) => [f.text, f.tone])).toEqual([
      ['집행기 연결됨', 'ok'],
      ['증권사 잔고 일치', 'ok'],
      ['안전 점검 통과', 'ok'],
      ['신규 진입 막힘', 'warn'],
      ['시계 어긋남 · 오차 0ms', 'warn'],
    ]);
    const stream = { ...h.services[2], execution_connected: false };
    expect(serviceFacts(stream)).toEqual([]);
    const off = { ...h.services[0], clock: { status: 'HEALTHY', healthy: true, offset_ns: -87563000, skew_budget_ns: 1e9, sync_fault: null } };
    expect(serviceFacts(off).at(-1)).toEqual({ text: '시계 정상 · 오차 88ms', tone: 'ok' });
    for (const f of [...runner, ...serviceFacts(off)]) expect(f.text).not.toMatch(CODE);
  });

  it('O-30: 1분 넘게 못 나간 보호 청산 · 손절은 안전 점검이 통과여도 맨 앞에 주의로 — 건수 · 분 · 사유 · 종목', () => {
    const h = health();
    const exits_held = {
      count: 4,
      since_unix_ns: (NOW - 450_000) * 1e6,
      reason: 'PREFLIGHT_UNOBSERVED: market_snapshot: no observation at or before 1 for LXP; and the feed holds no book of it',
      instruments: ['LXP', 'GCT', 'OMCL'],
    };
    const facts = serviceFacts({ ...h.services[0], exits_held }, NOW);
    expect(facts[0]).toEqual({
      text: '보호 청산·손절 4건이 7분째 못 나감 (시세 관측 없음 — market_snapshot: no observation at or before 1 for LXP; and the feed holds no book of it) · LXP, GCT, OMCL 등',
      tone: 'warn',
    });
    expect(facts.map((f) => f.text)).toContain('안전 점검 통과');
    const deferred = { ...exits_held, count: 1, reason: "DEFERRED: the tick's one paper send went to another order", instruments: ['GCT'] };
    expect(serviceFacts({ ...h.services[0], exits_held: deferred }, NOW)[0].text).toBe('보호 청산·손절 1건이 7분째 못 나감 (다른 주문에 보내기 차례를 뺏김) · GCT');
    expect(serviceFacts(h.services[0], NOW)[0].text).toBe('집행기 연결됨');
  });

  it('장부 — 세대가 맞으면 정상 한 줄, 어긋나면 수 · 쓰는 프로세스 · 갱신 나이', () => {
    const h = health();
    h.generations.push({ state_dir: 's', db: 'human.sqlite', generation: 3, expected_generation: 4, status: 'MISMATCH', blank_reason: null });
    const lines = ledgerFacts(h, NOW).map((f) => [f.text, f.tone]);
    expect(lines[0]).toEqual(['러너 장부 정상 · 러너가 씀 · 1.0초 전 갱신', 'ok']);
    expect(lines[1]).toEqual(['집행 장부 정상', 'ok']);
    expect(lines[2][1]).toBe('warn');
    expect(lines[2][0]).toContain('수동 주문 장부');
    expect(lines[2][0]).toContain('세대 3 — 기대 4');
  });
});
