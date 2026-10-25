/**
 * 스플래시 점검 줄 — plan/UI.md §4.1 "실제 점검 4줄".
 * 줄마다 실제 결과만 적는다: /ws/v1 연결 · ui.safety.v1 표면 스냅샷 + ui.health.v1 원천 파일·임포터 · ui.safety.v1 러너.
 * 실패·지연 줄은 호박색 사유를 적고 진행은 막지 않는다. 글은 한국어 사실만(2026-10-26 — hello seq · as-of · 파일 이름 · 원 코드 없음),
 * 서버가 보내지 않는 항목(계좌 동기화)은 줄을 만들지 않는다.
 */
import { NO_REASON, reasonText } from '../blank';
import { snapshotLive, type HealthEnvelope, type SafetyEnvelope } from '../data/contracts';
import { describeError, type TopicState, type WsState } from '../data/protocol';
import { kstStamp, seconds } from '../format';
import { say } from '../glossary';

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
  const label = '실시간 연결';
  switch (ws.status) {
    case 'disabled':
      return { id: 'stream', label, text: ws.reason ?? '연결하지 않음', tone: 'warn' };
    case 'open':
      return ws.helloAt !== null ? { id: 'stream', label, text: '연결됨', tone: 'ok' } : { id: 'stream', label, text: '연결됨 · 첫 응답 기다리는 중', tone: 'pending' };
    case 'closed':
      return { id: 'stream', label, text: '끊김 — 다시 연결하는 중, 계속 진행', tone: 'warn' };
    default:
      return { id: 'stream', label, text: '연결 중…', tone: 'pending' };
  }
}

function snapshotLine(safety: TopicState<SafetyEnvelope>, health: TopicState<HealthEnvelope>): BootLine {
  const label = '화면 자료';
  if (safety.kind === 'error' && !safety.env) {
    return { id: 'snapshot', label, text: `${describeError(safety.error)} — 계속 진행`, tone: 'warn' };
  }
  if (!safety.env) return { id: 'snapshot', label, text: '확인 중…', tone: 'pending' };
  const snap = safety.env.data.surface_snapshot;
  const parts: string[] = [];
  let tone: BootTone = 'ok';
  if (snap === null) {
    parts.push(`시각 정보 없음${safety.env.data.blank_reason ? ` — ${safety.env.data.blank_reason}` : ''}`);
    tone = 'warn';
  } else {
    if (snap.as_of) parts.push(`${kstStamp(snap.as_of)} 기준`);
    // 표면 스냅샷 어휘: LIVE 만 정상(§14).
    if (snapshotLive(snap) && snap.as_of !== null) parts.push('최신');
    else {
      parts.push(snap.status ? say('status', snap.status, '상태 이상') : `상태 값 없음 — ${reasonText(snap.blank_reason)}`);
      tone = 'warn';
    }
  }
  if (health.env) {
    const bad = health.env.source.files.filter((f) => f.status !== 'OK'); // source.files 어휘(OK·MISSING·UNREADABLE·STALE)
    if (bad.length) {
      tone = 'warn';
      parts.push(`원본 파일 ${bad.length}개 이상`);
    }
    const importer = health.env.data.importer;
    if (importer === null || importer.alive !== true) {
      tone = 'warn';
      parts.push(importer?.alive === false ? '갱신 멈춤' : '갱신 상태를 받지 못함');
    }
  } else if (health.kind === 'error') {
    tone = 'warn';
    parts.push(`서버 상태 조회 실패 — ${describeError(health.error)}`);
  }
  return { id: 'snapshot', label, text: parts.join(' · '), tone };
}

function runnerLine(safety: TopicState<SafetyEnvelope>): BootLine {
  const label = '러너';
  if (safety.kind === 'error' && !safety.env) return { id: 'runner', label, text: '운용 상태 조회 실패 — 계속 진행', tone: 'warn' };
  if (!safety.env) return { id: 'runner', label, text: '확인 중…', tone: 'pending' };
  const d = safety.env.data;
  const parts = [d.mode ? say('mode', d.mode) : `운용 모드 값 없음 — ${reasonText(d.mode_blank_reason ?? d.blank_reason)}`];
  const r = d.runner;
  let tone: BootTone = 'ok';
  if (r === null) {
    parts.push('러너 정보 없음');
    tone = 'warn';
  } else {
    parts.push(r.alive === true ? '가동' : r.alive === false ? '정지' : r.blank_reason ? '가동 여부 값 없음' : `가동 여부 값 없음 — ${NO_REASON}`);
    if (r.lifecycle_state && r.lifecycle_state !== 'READY') parts.push(say('lifecycle', r.lifecycle_state, '단계 값 없음'));
    if (r.alive !== true) tone = 'warn';
    if (r.heartbeat_age_sec !== null) parts.push(`맥박 ${seconds(r.heartbeat_age_sec)} 전`);
    if (r.blank_reason) parts.push(r.blank_reason);
  }
  return { id: 'runner', label, text: parts.join(' · '), tone };
}

export function bootLines(
  ws: WsState,
  safety: TopicState<SafetyEnvelope>,
  health: TopicState<HealthEnvelope>,
): BootLine[] {
  return [streamLine(ws), snapshotLine(safety, health), runnerLine(safety)];
}
