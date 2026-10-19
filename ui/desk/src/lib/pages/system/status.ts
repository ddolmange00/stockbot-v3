/**
 * 시스템 › 상태 — 회로도 램프 모델(TERDIEN 시안 SysStatus 10-19). 램프는 서버 값의 참·거짓·상태 코드에만 붙는다:
 * `ui.runtime_health.v1`(감독기·서비스·heartbeat·임대·세대·시계) + `ui.data_health.v1`(수집기 wire · lake 적재 시각).
 * 판정은 만들지 않는다 — 참·거짓이 없는 값(임대 갱신 시각·wire 재연결 수·lake 적재 시각)은 색 없는 '값' 램프(tone = info)로 그린다.
 * 시안에 있지만 계약에 없는 램프(KIS 구독 수·REST 사용량·판단 루프 지연·체결통보·화면 서버 응답·서비스 메모리/CPU)는 화면이 계약 공백으로 등록한다.
 */
import type { DataHealthData } from '../../data/stage6';
import type { RuntimeHealthData, ServiceRow } from '../../data/runtime';
import { adoptedDown, adoptedDownText } from '../../shell/serviceState';

export type LampTone = 'ok' | 'warn' | 'muted' | 'info';

/** 회로도 마디 — 서비스 코드(감독기 문서의 services) 또는 원천·저장소. */
export type NodeId = 'SOURCE' | 'STOCK_STREAM' | 'LAKE' | 'STOCK_RUNTIME' | 'STOCK_EXECD' | 'STOCK_BROKER_VIEW' | 'STOCK_SURFACE' | 'STOCKCTL';

export interface Lamp {
  id: string;
  node: NodeId;
  label: string;
  tone: LampTone;
  /** 짧은 값(서버 값 그대로 또는 나이). */
  value: string | null;
  tip: string | null;
}

export interface CircuitNode {
  id: NodeId;
  name: string;
  /** 보조 줄 — 실행 파일·단계(서버 값). */
  sub: string;
  /** 서비스 실행 중(감독기 running · 스냅샷 신선) — null = 서비스가 아니거나 모름. */
  alive: boolean | null;
}

export const SERVICE_NODES: readonly NodeId[] = ['STOCK_STREAM', 'STOCK_RUNTIME', 'STOCK_EXECD', 'STOCK_BROKER_VIEW', 'STOCK_SURFACE'];

const NODE_NAME: Record<NodeId, string> = {
  SOURCE: 'KIS 시세·REST',
  STOCK_STREAM: '수집기',
  LAKE: 'lake',
  STOCK_RUNTIME: '러너',
  STOCK_EXECD: '집행',
  STOCK_BROKER_VIEW: '브로커 읽기',
  STOCK_SURFACE: '데스크',
  STOCKCTL: '감독기',
};

const NODE_FILE: Record<NodeId, string> = {
  SOURCE: '원천',
  STOCK_STREAM: 'stock-stream',
  LAKE: 'D1 · M1 Parquet',
  STOCK_RUNTIME: 'stock-runtime',
  STOCK_EXECD: 'stock-execd',
  STOCK_BROKER_VIEW: 'stock-broker-view',
  STOCK_SURFACE: 'stock-surface',
  STOCKCTL: 'stockctl',
};

/** 나이 "0.5초" · "42초" · "3분" · "2시간" — 서버 시각과 지금의 차. */
export function age(iso: string | null, nowMs: number): string | null {
  if (!iso) return null;
  const sec = Math.max(0, (nowMs - Date.parse(iso)) / 1000);
  if (!Number.isFinite(sec)) return null;
  if (sec < 10) return `${sec.toFixed(1)}초`;
  if (sec < 60) return `${Math.round(sec)}초`;
  if (sec < 3600) return `${Math.floor(sec / 60)}분`;
  return `${Math.floor(sec / 3600)}시간`;
}

/** 가동 시간 "3:12" (시:분) — 시작 시각부터 지금까지. */
export function uptime(startedAt: string | null, nowMs: number): string | null {
  if (!startedAt) return null;
  const ms = nowMs - Date.parse(startedAt);
  if (!Number.isFinite(ms) || ms < 0) return null;
  const m = Math.floor(ms / 60000);
  return `${Math.floor(m / 60)}:${String(m % 60).padStart(2, '0')}`;
}

function bool(value: boolean | null | undefined, good: boolean): LampTone {
  if (value === null || value === undefined) return 'muted';
  return value === good ? 'ok' : 'warn';
}

export function serviceOf(d: RuntimeHealthData, id: NodeId): ServiceRow | null {
  return d.services.find((s) => s.service === id) ?? null;
}

/** 서비스 실행 램프 — 감독기 running · 스냅샷 신선. 맡은 실거래 집행의 미가동은 장애가 아니라 회색(serviceState). */
export function runLamp(s: ServiceRow | null, node: NodeId): Lamp {
  const id = `${node}:run`;
  if (!s) return { id, node, label: '실행', tone: 'muted', value: null, tip: '감독기 문서에 이 서비스 행이 없음' };
  if (adoptedDown(s)) return { id, node, label: '실행', tone: 'muted', value: '미가동', tip: adoptedDownText(s).text };
  const sup = s.supervisor;
  if (!sup || sup.running === null) return { id, node, label: '실행', tone: 'muted', value: null, tip: s.blank_reason ?? '감독기 실행 값 없음' };
  if (!sup.running) return { id, node, label: '실행', tone: 'warn', value: '멈춤', tip: sup.exit_code !== null ? `종료 코드 ${sup.exit_code}` : (sup.fault ?? null) };
  if (sup.health_stale) return { id, node, label: '실행', tone: 'warn', value: '스냅샷 낡음', tip: sup.last_snapshot_at ? `마지막 스냅샷 ${sup.last_snapshot_at}` : null };
  return { id, node, label: '실행', tone: sup.health_stale === null ? 'muted' : 'ok', value: s.lifecycle_state, tip: sup.fault };
}

export function alive(s: ServiceRow | null): boolean | null {
  if (!s?.supervisor || s.supervisor.running === null) return null;
  return s.supervisor.running && s.supervisor.health_stale !== true;
}

/** 회로도 마디(서버 서비스 행 기준) — 마디 이름·보조 줄은 고정 말 + 서버 단계 값. */
export function circuitNodes(d: RuntimeHealthData): CircuitNode[] {
  const sup = d.supervisors[0] ?? null;
  const nodes: CircuitNode[] = (['SOURCE', 'STOCK_STREAM', 'LAKE', 'STOCK_RUNTIME', 'STOCK_EXECD', 'STOCK_BROKER_VIEW', 'STOCK_SURFACE', 'STOCKCTL'] as NodeId[]).map((id) => {
    if (id === 'STOCKCTL')
      return { id, name: NODE_NAME[id], sub: [NODE_FILE[id], sup?.phase ?? null, sup?.pid !== null && sup?.pid !== undefined ? `PID ${sup.pid}` : null].filter(Boolean).join(' · '), alive: sup ? sup.status === 'OK' && sup.fault === null : null };
    if (id === 'SOURCE' || id === 'LAKE') return { id, name: NODE_NAME[id], sub: NODE_FILE[id], alive: null };
    // 수명 단계는 그 마디의 '실행' 램프 값이 말한다(한 사실 한 곳).
    return { id, name: NODE_NAME[id], sub: NODE_FILE[id], alive: alive(serviceOf(d, id)) };
  });
  return nodes;
}

/** 회로도 램프 전부(서버 값만). `data` = ui.data_health.v1(없으면 그 램프는 회색 + 사유). */
export function circuitLamps(d: RuntimeHealthData, data: DataHealthData | null, nowMs: number): Lamp[] {
  const lamps: Lamp[] = [];
  const runtime = serviceOf(d, 'STOCK_RUNTIME');
  const sup = d.supervisors[0] ?? null;

  // 감독기
  lamps.push(
    sup
      ? { id: 'STOCKCTL:doc', node: 'STOCKCTL', label: '감독', tone: sup.status === 'OK' && sup.fault === null ? 'ok' : 'warn', value: sup.phase, tip: sup.fault ?? sup.blank_reason }
      : { id: 'STOCKCTL:doc', node: 'STOCKCTL', label: '감독', tone: 'muted', value: null, tip: '러너 상태 폴더가 지정되지 않음' },
  );

  // 수집기
  lamps.push(runLamp(serviceOf(d, 'STOCK_STREAM'), 'STOCK_STREAM'));
  const col = data?.collector.rows[0] ?? null;
  const wire = col && col.wire && typeof col.wire === 'object' ? (col.wire as Record<string, unknown>) : null;
  const n = (k: string) => (wire && typeof wire[k] === 'number' ? (wire[k] as number) : null);
  lamps.push(
    wire
      ? { id: 'STOCK_STREAM:wire', node: 'STOCK_STREAM', label: '연결', tone: 'info', value: `재연결 ${n('reconnects') ?? '?'} · 거부 ${n('refused') ?? '?'}`, tip: col?.collector_state ? `수집기 ${col.collector_state}` : null }
      : { id: 'STOCK_STREAM:wire', node: 'STOCK_STREAM', label: '연결', tone: 'muted', value: null, tip: data === null ? '데이터 건강 모델을 아직 받지 못함' : (data.collector.blank_reason ?? col?.blank_reason ?? '수집기 wire 값 없음') },
  );

  // lake 적재(시장별 마지막 커밋 시각 — 신선도 판정은 러너 몫이라 색 없음)
  for (const m of ['KR', 'US'] as const) {
    const lake = data?.lake.markets[m] ?? null;
    lamps.push(
      lake && lake.status === 'OK'
        ? { id: `LAKE:${m}`, node: 'LAKE', label: m === 'KR' ? '국장 적재' : '미장 적재', tone: 'info', value: age(lake.committed_at, nowMs), tip: lake.latest_date ? `마지막 거래일 ${lake.latest_date}` : null }
        : { id: `LAKE:${m}`, node: 'LAKE', label: m === 'KR' ? '국장 적재' : '미장 적재', tone: lake ? 'warn' : 'muted', value: lake?.status ?? null, tip: lake?.blank_reason ?? (data === null ? '데이터 건강 모델을 아직 받지 못함' : null) },
    );
  }

  // 러너
  lamps.push(runLamp(runtime, 'STOCK_RUNTIME'));
  const hb = d.heartbeats?.[0] ?? null;
  lamps.push(
    hb
      ? { id: 'STOCK_RUNTIME:hb', node: 'STOCK_RUNTIME', label: '맥박', tone: hb.status === 'LIVE' ? 'ok' : hb.status === 'STALE' ? 'warn' : 'muted', value: hb.age_sec !== null ? `${hb.age_sec}초` : hb.status, tip: hb.blank_reason ?? (hb.sequence !== null ? `순번 ${hb.sequence}` : null) }
      : { id: 'STOCK_RUNTIME:hb', node: 'STOCK_RUNTIME', label: '맥박', tone: 'muted', value: null, tip: d.heartbeats === null ? '서버가 heartbeat 표를 싣지 않음' : '러너 heartbeat 행 없음' },
  );
  const gens = d.generations;
  const gensOk = gens.filter((g) => g.status === 'OK').length;
  lamps.push({ id: 'STOCK_RUNTIME:gen', node: 'STOCK_RUNTIME', label: '세대', tone: gens.length === 0 ? 'muted' : gensOk === gens.length ? 'ok' : 'warn', value: gens.length ? `${gensOk}/${gens.length}` : null, tip: gens.map((g) => `${g.db} ${g.generation ?? '?'}/${g.expected_generation}`).join(' · ') || null });
  const lease = d.leases.find((l) => l.writer === 'STOCK_RUNTIME') ?? d.leases[0] ?? null;
  lamps.push({ id: 'STOCK_RUNTIME:lease', node: 'STOCK_RUNTIME', label: '쓰기 임대', tone: lease ? 'info' : 'muted', value: lease ? age(lease.heartbeat_at, nowMs) : null, tip: lease ? `${lease.db} · ${lease.writer} · PID ${lease.pid}` : '쓰기 임대 행 없음' });
  const clock = runtime?.clock ?? null;
  lamps.push({ id: 'STOCK_RUNTIME:clock', node: 'STOCK_RUNTIME', label: '시계', tone: bool(clock?.healthy, true), value: clock?.status ?? null, tip: clock ? [clock.offset_ns !== null ? `차 ${(clock.offset_ns / 1e6).toFixed(3)}ms` : null, clock.skew_budget_ns !== null ? `허용 ${(clock.skew_budget_ns / 1e6).toFixed(0)}ms` : null, clock.sync_fault].filter(Boolean).join(' · ') || null : '러너 시계 값 없음' });

  // 집행
  const execd = serviceOf(d, 'STOCK_EXECD');
  lamps.push(runLamp(execd, 'STOCK_EXECD'));
  lamps.push({ id: 'STOCK_EXECD:conn', node: 'STOCK_EXECD', label: 'execd 연결', tone: bool(runtime?.execution_connected, true), value: null, tip: '러너 스냅샷 execution_connected' });
  lamps.push({ id: 'STOCK_EXECD:host', node: 'STOCK_EXECD', label: '호스트 안전', tone: bool(runtime?.host_safety_verified, true), value: null, tip: '러너 스냅샷 host_safety_verified' });
  lamps.push({ id: 'STOCK_EXECD:risk', node: 'STOCK_EXECD', label: '신규 위험 차단', tone: bool(runtime?.new_risk_blocked, false), value: runtime?.new_risk_blocked === true ? '켜짐' : runtime?.new_risk_blocked === false ? '꺼짐' : null, tip: '켜짐 = 새 진입을 받지 않음(보호 청산은 계속)' });

  // 브로커
  lamps.push(runLamp(serviceOf(d, 'STOCK_BROKER_VIEW'), 'STOCK_BROKER_VIEW'));
  lamps.push({ id: 'STOCK_BROKER_VIEW:truth', node: 'STOCK_BROKER_VIEW', label: '브로커 진실', tone: bool(runtime?.broker_truth_healthy, true), value: null, tip: '러너 스냅샷 broker_truth_healthy' });

  // 데스크
  lamps.push(runLamp(serviceOf(d, 'STOCK_SURFACE'), 'STOCK_SURFACE'));
  return lamps;
}

/** 요약 줄 숫자 — 판정 가능한 램프(ok·warn) 중 ok 수. 회색·값 램프는 세지 않는다. */
export function lampScore(lamps: readonly Lamp[]): { ok: number; judged: number; warn: Lamp[] } {
  const judged = lamps.filter((l) => l.tone === 'ok' || l.tone === 'warn');
  return { ok: judged.filter((l) => l.tone === 'ok').length, judged: judged.length, warn: judged.filter((l) => l.tone === 'warn') };
}

/** 두 마디 사이 선에 흐름 점을 그릴까 — 양 끝 서비스가 모두 살아 있을 때만(원천·lake 는 끝 하나만 본다). 끊기면 멈춤. */
export function flowing(nodes: readonly CircuitNode[], a: NodeId, b: NodeId): boolean {
  const pick = (id: NodeId) => nodes.find((n) => n.id === id)?.alive ?? null;
  const ends = [a, b].filter((id) => id !== 'SOURCE' && id !== 'LAKE').map(pick);
  return ends.length > 0 && ends.every((x) => x === true);
}
