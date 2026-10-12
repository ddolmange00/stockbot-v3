/**
 * 스플래시 점검 줄 — plan/UI.md §4.1 "실제 점검 4줄".
 * 줄마다 실제 결과만 적는다: /ws/v1 연결 · ui.safety.v1 표면 스냅샷 + ui.health.v1 원천 파일·임포터 · ui.safety.v1 러너 · 계좌 동기화.
 * 실패·지연 줄은 호박색 사유를 적고 진행은 막지 않는다. §14 셸 모델에 없는 항목은 "계약 공백"으로 적는다.
 */
import { NO_REASON, reasonText } from '../blank';
import { snapshotLive, type HealthEnvelope, type SafetyEnvelope } from '../data/contracts';
import { describeError, type TopicState, type WsState } from '../data/protocol';
import { kstStamp, seconds } from '../format';

export type BootTone = 'pending' | 'ok' | 'warn' | 'gap';

/** 스플래시 변형: 콜드 스타트 · 같은 날 재실행(0.4초) · 모션 줄이기 · 모션 줄이기 + 같은 날. */
export type SplashVariant = 'full' | 'short' | 'reduced' | 'reduced-short';

export interface BootLine {
  id: 'stream' | 'snapshot' | 'runner' | 'account';
  label: string;
  text: string;
  tone: BootTone;
}

function streamLine(ws: WsState): BootLine {
  const label = '변경 스트림 /ws/v1';
  switch (ws.status) {
    case 'disabled':
      return { id: 'stream', label, text: ws.reason ?? '연결하지 않음', tone: 'warn' };
    case 'open':
      return ws.helloAt !== null
        ? { id: 'stream', label, text: `hello seq ${ws.seq ?? '—'} · ${ws.helloMs ?? '—'}ms`, tone: 'ok' }
        : { id: 'stream', label, text: '연결됨 · hello 대기', tone: 'pending' };
    case 'closed':
      return { id: 'stream', label, text: `${ws.reason ?? '연결 끊김'} — 재연결 예약, 계속 진행`, tone: 'warn' };
    default:
      return { id: 'stream', label, text: '연결 중…', tone: 'pending' };
  }
}

function snapshotLine(safety: TopicState<SafetyEnvelope>, health: TopicState<HealthEnvelope>): BootLine {
  const label = '표면 스냅샷';
  if (safety.kind === 'error' && !safety.env) {
    return { id: 'snapshot', label, text: `${describeError(safety.error)} — 계속 진행`, tone: 'warn' };
  }
  if (!safety.env) return { id: 'snapshot', label, text: '확인 중…', tone: 'pending' };
  const snap = safety.env.data.surface_snapshot;
  const parts: string[] = [];
  let tone: BootTone = 'ok';
  if (snap === null) {
    parts.push(`정보 없음${safety.env.data.blank_reason ? ` — ${safety.env.data.blank_reason}` : ''}`);
    tone = 'warn';
  } else {
    parts.push(snap.as_of ? `as-of ${kstStamp(snap.as_of)}` : `as-of 없음${snap.blank_reason ? ` — ${snap.blank_reason}` : ''}`);
    // as-of 가 없을 때 사유는 바로 앞 조각이 이미 말했다 — 되풀이하지 않는다.
    parts.push(snap.status ?? (snap.as_of === null && snap.blank_reason ? '상태 값 없음' : `상태 값 없음 — ${reasonText(snap.blank_reason)}`));
    if (!snapshotLive(snap) || snap.as_of === null) tone = 'warn'; // 표면 스냅샷 어휘: LIVE 만 정상(§14)
  }
  if (health.env) {
    const files = health.env.source.files;
    const bad = files.filter((f) => f.status !== 'OK'); // source.files 어휘(OK·MISSING·UNREADABLE·STALE)
    parts.push(`원천 ${files.length - bad.length}/${files.length} OK`);
    if (bad.length) {
      tone = 'warn';
      parts.push(bad.map((f) => `${f.name} ${f.status}`).join(', '));
    }
    const importer = health.env.data.importer;
    if (importer === null || importer.alive !== true) {
      tone = 'warn';
      parts.push(
        importer?.alive === false
          ? '임포터 정지'
          : `${importer === null ? '임포터 기록 없음' : '임포터 가동 여부 값 없음'} — ${reasonText(importer?.blank_reason ?? health.env.data.blank_reason)}`,
      );
    }
  } else if (health.kind === 'error') {
    tone = 'warn';
    parts.push(`health ${describeError(health.error)}`);
  } else {
    parts.push('health 확인 중');
  }
  return { id: 'snapshot', label, text: parts.join(' · '), tone };
}

function runnerLine(safety: TopicState<SafetyEnvelope>): BootLine {
  const label = '러너';
  if (safety.kind === 'error' && !safety.env) return { id: 'runner', label, text: '안전 조회 실패 — 계속 진행', tone: 'warn' };
  if (!safety.env) return { id: 'runner', label, text: '확인 중…', tone: 'pending' };
  const d = safety.env.data;
  const parts = [d.mode ?? `모드 값 없음 — ${reasonText(d.mode_blank_reason ?? d.blank_reason)}`];
  const r = d.runner;
  let tone: BootTone = 'ok';
  if (r === null) {
    parts.push('러너 정보 없음');
    tone = 'warn';
  } else {
    if (r.source === 'RUST_RUNTIME') parts.push(`Rust 러너${r.lifecycle_state ? ` ${r.lifecycle_state}` : ''}`);
    parts.push(r.alive === true ? '가동' : r.alive === false ? '정지' : r.blank_reason ? '가동 여부 값 없음' : `가동 여부 값 없음 — ${NO_REASON}`);
    if (r.alive !== true) tone = 'warn';
    parts.push(r.heartbeat_age_sec !== null ? `heartbeat ${seconds(r.heartbeat_age_sec)}` : 'heartbeat 없음');
    if (r.watchdog_verdict !== null) parts.push(`watchdog ${r.watchdog_verdict}`);
    if (r.blank_reason) parts.push(r.blank_reason);
  }
  return { id: 'runner', label, text: parts.join(' · '), tone };
}

const ACCOUNT_LINE: BootLine = {
  id: 'account',
  label: '계좌 동기화',
  text: '아직 연결 안 됨 — 서버가 계좌 동기화 상태를 보내지 않음',
  tone: 'gap',
};

export function bootLines(
  ws: WsState,
  safety: TopicState<SafetyEnvelope>,
  health: TopicState<HealthEnvelope>,
): BootLine[] {
  return [streamLine(ws), snapshotLine(safety, health), runnerLine(safety), ACCOUNT_LINE];
}
