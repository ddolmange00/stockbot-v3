/**
 * 시스템 › 상태판(FIX-1025 E14) — 한 화면에 세 표: 프로세스(감독기 · 러너 · 집행기 · 시세 수집기 · 증권사 조회기 · 데스크 서버) ·
 * 마지막 자료 시각(러너 맥박 · 시장별 일봉 적재) · 배치 작업 마지막 실행(작업 래퍼의 `job_run.v1`). 원천 = `ui.runtime_health.v1`
 * (감독기 · 자식 · 맥박) + `ui.data_health.v1`(lake · 일봉 적재 로그 · 작업 기록). 판정은 서버 값 그대로다 — 멈춤 · 응답 기록 멈춤 ·
 * 맥박 멈춤은 감독기 · 러너가 적은 참·거짓, 자료 시각은 시각만(신선도 판정은 러너 몫이라 색 없음), 작업 결과는 래퍼가 적은 종료 코드.
 * 글은 한국어만 — 서비스 id · 실패 원문 · 경로 · 작업 파일 이름은 보이지 않는다(E13).
 */
import type { RuntimeHealthData, ServiceRow } from '../../data/runtime';
import { ACCOUNT_MARKETS, type DataHealthData, type JobRunRow, type JobsBlock } from '../../data/stage6';
import { say } from '../../glossary';
import { faultText, serviceName } from '../../shell/processCaution';
import { adoptedDown, adoptedDownText } from '../../shell/serviceState';

/** 칸 색 — ok 정상 · warn 주의 · crit 멈춤 · muted 값 없음/회색 · info 값만(판정 없음). */
export type Tone = 'ok' | 'warn' | 'crit' | 'muted' | 'info';

export interface ProcessRow {
  key: string;
  name: string;
  tone: Tone;
  state: string;
  /** 기동 시각(감독기 값). */
  since: string | null;
  /** 마지막 상태 기록 시각(감독기 값). */
  last: string | null;
  restarts: number | null;
  note: string | null;
}

export interface TimeRow {
  key: string;
  name: string;
  at: string | null;
  tone: Tone;
  note: string | null;
}

export interface JobRow {
  key: string;
  name: string;
  tone: Tone;
  state: string;
  started_at: string | null;
  finished_at: string | null;
  /** 걸린 시간(끝 − 시작, 서버 시각의 차). */
  took: string | null;
  note: string | null;
}

/** 나이 "0.5초" · "42초" · "3분" · "2시간" · "3일" — 서버 시각과 지금의 차. 48시간부터는 날로(폰 점검 10-26: "25831시간 전"). */
export function age(iso: string | null, nowMs: number): string | null {
  if (!iso) return null;
  const sec = Math.max(0, (nowMs - Date.parse(iso)) / 1000);
  if (!Number.isFinite(sec)) return null;
  if (sec < 10) return `${sec.toFixed(1)}초`;
  if (sec < 60) return `${Math.round(sec)}초`;
  if (sec < 3600) return `${Math.floor(sec / 60)}분`;
  if (sec < 48 * 3600) return `${Math.floor(sec / 3600)}시간`;
  return `${Math.floor(sec / 86400)}일`;
}

/** 가동 시간 "3시간 12분" · "42분" · "2일 5시간" — 시작 시각부터 지금까지. */
export function uptime(startedAt: string | null, nowMs: number): string | null {
  if (!startedAt) return null;
  const ms = nowMs - Date.parse(startedAt);
  if (!Number.isFinite(ms) || ms < 0) return null;
  const m = Math.floor(ms / 60000);
  if (m < 60) return `${m}분`;
  const h = Math.floor(m / 60);
  if (h < 24) return `${h}시간${m % 60 ? ` ${m % 60}분` : ''}`;
  return `${Math.floor(h / 24)}일${h % 24 ? ` ${h % 24}시간` : ''}`;
}

/** 두 시각의 차 "3분 12초" · "1시간 4분" · "8초". */
export function span(from: string | null, to: string | null): string | null {
  if (!from || !to) return null;
  const sec = Math.round((Date.parse(to) - Date.parse(from)) / 1000);
  if (!Number.isFinite(sec) || sec < 0) return null;
  if (sec < 60) return `${sec}초`;
  if (sec < 3600) return `${Math.floor(sec / 60)}분${sec % 60 ? ` ${sec % 60}초` : ''}`;
  const m = Math.floor(sec / 60);
  return `${Math.floor(m / 60)}시간${m % 60 ? ` ${m % 60}분` : ''}`;
}

const FILE_WORD: Readonly<Record<string, string>> = {
  MISSING: '상태 기록 파일 없음',
  UNREADABLE: '상태 기록 파일을 읽지 못함',
  STALE: '상태 기록이 멈춤',
};

function serviceRow(s: ServiceRow): ProcessRow {
  const sup = s.supervisor;
  const base = {
    key: `svc:${s.state_dir}:${s.service ?? s.file}`,
    name: serviceName(s.service),
    since: sup?.started_at ?? null,
    last: sup?.last_snapshot_at ?? null,
    restarts: sup?.restarts ?? null,
  };
  const fault = sup?.fault ?? s.fault;
  const faultNote = fault ? faultText(fault, sup?.restarts ?? null) : null;
  if (adoptedDown(s)) return { ...base, tone: 'muted', state: '미가동', note: adoptedDownText(s).text };
  if (sup?.running === false) return { ...base, tone: 'crit', state: '멈춤', note: faultNote ?? (sup.restarts ? `재시작 ${sup.restarts}회` : null) };
  if (!sup || sup.running === null) return { ...base, tone: 'muted', state: '실행 값 없음', note: s.blank_reason ?? '감독기가 이 자식의 실행 여부를 적지 않음' };
  if (sup.health_stale === true) return { ...base, tone: 'warn', state: '응답 기록 멈춤', note: faultNote };
  if (s.status !== 'OK') return { ...base, tone: 'warn', state: FILE_WORD[s.status] ?? '상태 기록 이상', note: faultNote ?? s.blank_reason };
  return { ...base, tone: faultNote ? 'warn' : 'ok', state: '가동', note: faultNote };
}

/** 프로세스 표 — 감독기 줄(배포 폴더마다) 뒤에 그 감독기의 자식 줄. 맡는다고 적었는데 줄이 없는 자식은 "상태 기록 없음". */
export function processRows(d: RuntimeHealthData): ProcessRow[] {
  const rows: ProcessRow[] = [];
  for (const sup of d.supervisors) {
    const phase = sup.phase ? say('supervisorPhase', sup.phase) : null;
    const down = sup.phase === 'FAILED' || sup.phase === 'STOPPED' || sup.fault !== null;
    rows.push({
      key: `sup:${sup.state_dir}`,
      name: '감독기',
      tone: sup.status !== 'OK' ? 'warn' : down ? 'crit' : phase ? 'ok' : 'muted',
      state: sup.status !== 'OK' ? (FILE_WORD[sup.status] ?? '상태 기록 이상') : (phase ?? '단계 값 없음'),
      since: sup.started_at,
      last: sup.observed_at,
      restarts: null,
      note: sup.fault ? faultText(sup.fault, null) : sup.blank_reason,
    });
    for (const s of d.services.filter((x) => x.state_dir === sup.state_dir)) rows.push(serviceRow(s));
    for (const id of sup.services ?? []) {
      if (!d.services.some((s) => s.state_dir === sup.state_dir && s.service === id)) {
        rows.push({ key: `svc:${sup.state_dir}:${id}:absent`, name: serviceName(id), tone: 'muted', state: '상태 기록 없음', since: null, last: null, restarts: null, note: '감독기가 맡은 자식인데 데스크가 그 상태를 받지 못함' });
      }
    }
  }
  // 감독기 줄이 없는 배포 폴더의 자식(감독기 문서 없음)도 빠뜨리지 않는다.
  const dirs = new Set(d.supervisors.map((s) => s.state_dir));
  for (const s of d.services.filter((x) => !dirs.has(x.state_dir))) rows.push(serviceRow(s));
  return rows;
}

const MARKET_WORD = { KR: '국장', US: '미장' } as const;

/** 마지막 자료 시각 — 시각만 싣는다. 색은 서버 판정(맥박 LIVE/STALE · 적재 종료 코드 · 파티션 상태)이 있을 때만. */
export function timeRows(d: RuntimeHealthData, data: DataHealthData | null): TimeRow[] {
  const rows: TimeRow[] = [];
  for (const hb of d.heartbeats ?? []) {
    rows.push({
      key: `hb:${hb.state_dir}`,
      name: '러너 맥박',
      at: hb.sent_at,
      tone: hb.status === 'LIVE' ? 'ok' : hb.status === 'STALE' ? 'crit' : 'muted',
      note: hb.status === 'STALE' ? '러너 맥박 멈춤' : hb.status === 'MISSING' ? '러너가 이 배포 폴더에서 기동된 적 없음' : hb.blank_reason,
    });
  }
  if (d.heartbeats === null) rows.push({ key: 'hb', name: '러너 맥박', at: null, tone: 'muted', note: '이 서버 판본은 러너 맥박을 싣지 않음' });
  for (const m of ACCOUNT_MARKETS) {
    const lake = data?.lake.markets[m] ?? null;
    rows.push({
      key: `lake:${m}`,
      name: `${MARKET_WORD[m]} 일봉 저장`,
      at: lake?.status === 'OK' ? lake.committed_at : null,
      tone: lake === null ? 'muted' : lake.status === 'OK' ? 'info' : 'warn',
      note:
        lake === null
          ? '자료 상태를 아직 받지 못함'
          : lake.status === 'OK'
            ? lake.latest_date
              ? `마지막 거래일 ${lake.latest_date}`
              : null
            : (lake.blank_reason ?? say('status', lake.status)),
    });
    const g = data?.ingest.markets[m] ?? null;
    rows.push({
      key: `ingest:${m}`,
      name: `${MARKET_WORD[m]} 일봉 적재 작업`,
      at: g ? (g.finished_at ?? g.started_at) : null,
      tone: g === null ? 'muted' : g.unfinished ? 'warn' : g.exit === null ? 'muted' : g.exit === 0 ? 'ok' : 'crit',
      note:
        g === null
          ? '자료 상태를 아직 받지 못함'
          : g.unfinished
            ? '시작 뒤 끝난 기록 없음'
            : g.exit === null
              ? (g.blank_reason ?? '적재 기록 없음')
              : g.exit === 0
                ? '정상 끝남'
                : `실패 — 종료 코드 ${g.exit}`,
    });
  }
  return rows;
}

// ── 서비스 세부 · 장부(시스템 › 상태판 아래쪽) ──

export interface Fact {
  text: string;
  tone: Tone;
}

/** 시계 오차 "84ms"(서버 offset_ns 의 절댓값, 정수 ms). */
function offsetMs(ns: number): string {
  return `${Math.round(Math.abs(ns) / 1e6)}ms`;
}

/**
 * 자식이 스스로 적은 안전 칸(참·거짓)을 한국어 사실로 — 값이 있는 칸만(값 없는 칸은 줄을 만들지 않는다). 격리는 걸렸을 때만.
 * 집행기 연결 '아니오'는 다른 안전 칸을 적는 자식(러너 · 집행기)에서만 뜻이 있다 — 칸을 적지 않는 자식(수집기 · 데스크 서버 ·
 * 증권사 조회기)은 집행기에 붙지 않는 것이 정상이다.
 */
export function serviceFacts(s: ServiceRow, nowMs: number = Date.now()): Fact[] {
  const out: Fact[] = [];
  // O-30: 집행기가 1분 넘게 못 보낸 위험 감소 주문 — 안전 칸이 다 통과여도 맨 앞에(11-03 밤 미장 청산 · 손절이 전부 막힌 동안
  // 이 화면은 '안전 점검 통과'만 보였다).
  const held = s.exits_held;
  if (held) {
    const minutes = Math.max(1, Math.floor((nowMs - held.since_unix_ns / 1e6) / 60_000));
    const names = held.instruments.length ? ` · ${held.instruments.join(', ')}${held.count > held.instruments.length ? ' 등' : ''}` : '';
    out.push({ text: `보호 청산·손절 ${held.count}건이 ${minutes}분째 못 나감 (${heldWhy(held.reason)})${names}`, tone: 'warn' });
  }
  const reportsSafety = s.host_safety_verified !== null || s.broker_truth_healthy !== null || s.new_risk_blocked !== null;
  if (s.execution_connected === true) out.push({ text: '집행기 연결됨', tone: 'ok' });
  else if (s.execution_connected === false && reportsSafety) out.push({ text: '집행기 연결 끊김', tone: 'warn' });
  if (s.broker_truth_healthy !== null) out.push(s.broker_truth_healthy ? { text: '증권사 잔고 일치', tone: 'ok' } : { text: '증권사 잔고 불일치', tone: 'warn' });
  if (s.host_safety_verified !== null) out.push(s.host_safety_verified ? { text: '안전 점검 통과', tone: 'ok' } : { text: '안전 점검 못 통과', tone: 'warn' });
  if (s.new_risk_blocked !== null) out.push(s.new_risk_blocked ? { text: '신규 진입 막힘', tone: 'warn' } : { text: '신규 진입 열림', tone: 'ok' });
  if (s.fenced === true) out.push({ text: '격리됨', tone: 'warn' });
  if (s.dirty_restart === true) out.push({ text: '비정상 종료 뒤 다시 켜짐', tone: 'warn' });
  const c = s.clock;
  if (c) {
    const off = c.offset_ns !== null && c.offset_ns !== undefined ? ` · 오차 ${offsetMs(Number(c.offset_ns))}` : '';
    if (c.healthy === true) out.push({ text: `시계 정상${off}`, tone: 'ok' });
    else out.push({ text: `시계 ${say('clock', c.status, '상태 없음')}${off}`, tone: c.healthy === false ? 'warn' : 'muted' });
    if (c.sync_fault) out.push({ text: '시각 맞추기 실패 기록 있음', tone: 'warn' });
  }
  return out;
}

/** O-30: 묶인 청산의 사유 — 집행기 사유 코드를 말로(뒤 원문은 그대로 붙인다). */
export function heldWhy(reason: string): string {
  const [code, ...rest] = reason.split(': ');
  const detail = rest.join(': ');
  if (code === 'PREFLIGHT_UNOBSERVED') return `시세 관측 없음${detail ? ` — ${detail}` : ''}`;
  if (code === 'DEFERRED') return '다른 주문에 보내기 차례를 뺏김';
  return reason;
}

/** 장부 파일 → 화면 이름. */
export function ledgerName(db: string): string {
  if (db.includes('execution')) return '집행 장부';
  if (db.includes('runtime')) return '러너 장부';
  if (db.includes('human')) return '수동 주문 장부';
  return '장부';
}

/** 장부 한 줄씩 — 세대가 맞으면 "정상", 어긋나면 그 수. 쓰는 프로세스 · 마지막 갱신은 임대 기록에서. */
export function ledgerFacts(d: RuntimeHealthData, nowMs: number): Fact[] {
  return d.generations.map((g) => {
    const lease = d.leases.find((l) => l.state_dir === g.state_dir && l.db === g.db) ?? null;
    const who = lease ? ` · ${serviceName(lease.writer)}가 씀${lease.heartbeat_at ? ` · ${age(lease.heartbeat_at, nowMs)} 전 갱신` : ''}` : '';
    if (g.status === 'OK' && g.generation === g.expected_generation) return { text: `${ledgerName(g.db)} 정상${who}`, tone: 'ok' };
    const gen = g.generation === null ? '세대 기록 없음' : `세대 ${g.generation} — 기대 ${g.expected_generation}`;
    return { text: `${ledgerName(g.db)} ${say('status', g.status, '상태 이상')} · ${gen}${g.blank_reason ? ` · ${g.blank_reason}` : ''}${who}`, tone: 'warn' };
  });
}

const JOB_ORDER: Record<string, number> = { FAILED: 0, UNREADABLE: 1, RUNNING: 2, SUCCEEDED: 3 };

function jobRow(r: JobRunRow, i: number): JobRow {
  const key = `job:${r.state_dir}:${r.file}`;
  // 깨진 기록은 이름 칸을 못 읽었다 — 어느 작업인지는 기록 파일 이름(= 예약 작업 이름, `.json` 뺌)으로 알린다.
  if (r.status === 'UNREADABLE') {
    const note = [r.blank_reason, `기록 파일 ${r.file.replace(/\.json$/, '')}`].filter(Boolean).join(' · ');
    return { key, name: r.label ?? `읽지 못한 작업 기록 ${i + 1}`, tone: 'warn', state: '기록을 읽지 못함', started_at: null, finished_at: null, took: null, note };
  }
  const name = r.label ?? '이름 없는 작업';
  if (r.state === 'RUNNING') return { key, name, tone: 'muted', state: '실행 중', started_at: r.started_at, finished_at: null, took: null, note: r.finished_at_blank_reason };
  if (r.state === 'FAILED') return { key, name, tone: 'crit', state: `실패 — 종료 코드 ${r.exit_code}`, started_at: r.started_at, finished_at: r.finished_at, took: span(r.started_at, r.finished_at), note: null };
  return { key, name, tone: 'ok', state: '정상 끝남', started_at: r.started_at, finished_at: r.finished_at, took: span(r.started_at, r.finished_at), note: null };
}

/** 배치 작업 표 — 실패 · 읽지 못한 기록이 먼저, 그다음 실행 중 · 정상(같은 줄은 이름 순). */
export function jobRows(jobs: JobsBlock): JobRow[] {
  let unreadable = 0;
  return jobs.rows
    .map((r) => ({ r, order: JOB_ORDER[r.status === 'UNREADABLE' ? 'UNREADABLE' : (r.state ?? 'UNREADABLE')] ?? 1 }))
    .sort((a, b) => a.order - b.order || (a.r.label ?? '').localeCompare(b.r.label ?? '', 'ko'))
    .map(({ r }) => jobRow(r, r.status === 'UNREADABLE' ? unreadable++ : 0));
}

/** 요약 줄 — 프로세스 가동 수 · 멈춤 이름 · 배치 실패 수(서버 값의 셈). */
export function boardSummary(procs: readonly ProcessRow[], jobs: readonly JobRow[]): { up: number; total: number; down: string[]; jobsFailed: number; jobsBroken: number } {
  const judged = procs.filter((p) => p.tone !== 'muted');
  return {
    up: judged.filter((p) => p.tone === 'ok').length,
    total: judged.length,
    down: procs.filter((p) => p.tone === 'crit').map((p) => `${p.name} ${p.state}`),
    jobsFailed: jobs.filter((j) => j.tone === 'crit').length,
    jobsBroken: jobs.filter((j) => j.state === '기록을 읽지 못함').length,
  };
}
