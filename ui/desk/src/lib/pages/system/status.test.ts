/** 시스템 › 상태 램프 — 서버 참·거짓에만 색, 모르는 값은 회색, 값만 있는 칸은 색 없음, 흐름 점은 양 끝이 살아 있을 때만. */
import { describe, expect, it } from 'vitest';
import type { RuntimeHealthData } from '../../data/runtime';
import type { DataHealthData } from '../../data/stage6';
import { age, circuitLamps, circuitNodes, flowing, lampScore, uptime } from './status';

const NOW = Date.parse('2026-10-19T09:45:47Z');

function svc(service: string, extra: Record<string, unknown> = {}) {
  return {
    state_dir: 's',
    service,
    file: service.toLowerCase(),
    status: 'OK',
    supervisor: { pid: 1, running: true, restarts: 0, started_at: null, last_snapshot_at: null, observed_at: null, health_stale: false, exit_code: null, fault: null },
    lifecycle_state: 'READY',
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
  collector: { rows: [{ collector_state: 'IDLE', wire: { held: 0, pending: 0, reconnects: 2, refused: 0 }, blank_reason: null }], blank_reason: null },
  lake: { markets: { KR: { status: 'OK', committed_at: '2026-10-19T09:45:31Z', latest_date: '2026-10-19', blank_reason: null }, US: { status: 'MISSING', committed_at: null, latest_date: null, blank_reason: '파티션 없음' } } },
} as unknown as DataHealthData;

describe('circuitLamps', () => {
  it('서버 참·거짓 그대로 — 시계 healthy=false 는 주의, 신규 위험 차단 참은 주의, 모르는 서비스는 회색', () => {
    const lamps = circuitLamps(health(), data, NOW);
    const by = (id: string) => lamps.find((l) => l.id === id)!;
    expect(by('STOCK_RUNTIME:clock').tone).toBe('warn');
    expect(by('STOCK_RUNTIME:clock').value).toBe('SKEWED');
    expect(by('STOCK_EXECD:risk').tone).toBe('warn');
    expect(by('STOCK_EXECD:conn').tone).toBe('ok');
    expect(by('STOCK_SURFACE:run').tone).toBe('muted');
    expect(by('STOCK_BROKER_VIEW:run').tone).toBe('muted');
    expect(by('STOCK_RUNTIME:hb').tone).toBe('ok');
    expect(by('STOCK_RUNTIME:gen')).toMatchObject({ tone: 'ok', value: '2/2' });
  });

  it('참·거짓이 없는 값은 색 없는 값 램프 · 없는 모델은 회색 + 사유', () => {
    const lamps = circuitLamps(health(), data, NOW);
    expect(lamps.find((l) => l.id === 'STOCK_STREAM:wire')).toMatchObject({ tone: 'info', value: '재연결 2 · 거부 0' });
    expect(lamps.find((l) => l.id === 'LAKE:KR')).toMatchObject({ tone: 'info', value: '16초' });
    expect(lamps.find((l) => l.id === 'LAKE:US')).toMatchObject({ tone: 'warn', value: 'MISSING' });
    const none = circuitLamps(health(), null, NOW);
    expect(none.find((l) => l.id === 'STOCK_STREAM:wire')).toMatchObject({ tone: 'muted', tip: '데이터 건강 모델을 아직 받지 못함' });
  });

  it('요약 = 판정 가능한 램프 중 정상 수(회색·값 램프 제외)', () => {
    const s = lampScore(circuitLamps(health(), data, NOW));
    expect(s.judged).toBe(s.ok + s.warn.length);
    expect(s.warn.map((l) => l.id).sort()).toEqual(['LAKE:US', 'STOCK_EXECD:risk', 'STOCK_RUNTIME:clock']);
  });
});

describe('회로 마디·흐름', () => {
  it('흐름 점은 양 끝 서비스가 모두 살아 있을 때만', () => {
    const nodes = circuitNodes(health());
    expect(flowing(nodes, 'STOCK_RUNTIME', 'STOCK_EXECD')).toBe(true);
    expect(flowing(nodes, 'STOCK_RUNTIME', 'STOCK_SURFACE')).toBe(false);
    expect(flowing(nodes, 'LAKE', 'STOCK_RUNTIME')).toBe(true);
    expect(nodes.find((n) => n.id === 'STOCKCTL')!.sub).toBe('stockctl · SERVING · PID 24052');
  });

  it('나이·가동 시간', () => {
    expect(age('2026-10-19T09:45:46.5Z', NOW)).toBe('0.5초');
    expect(age(null, NOW)).toBeNull();
    expect(uptime('2026-10-19T07:13:37Z', NOW)).toBe('2:32');
  });
});
