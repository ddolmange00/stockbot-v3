/**
 * 주의 목록 — 주의 띠(§4.3)와 마스터 경보 램프(§4.2 T4)가 함께 쓰는 한 벌. 항목은 관측 사실만(이 순서):
 *  - 연결: 변경 스트림(/ws/v1)이 5초 넘게 끊김(§14 — 값이 멈춰 있을 수 있음) · 안전 조회(ui.safety.v1) 실패 + [다시 시도]
 *  - 표면 서버: health 조회 실패 · 임포터 정지(alive=false) · 임포터 상태 미상 — [다시 시도] = health 즉시 재조회
 *  - 프로세스(FIX-1025 E1, `processCaution.ts`): 감독기 · 러너 · 집행기 · 시세 수집기 멈춤 · 응답 기록 멈춤 · 실패 기록 · 러너 맥박 멈춤
 *    (`ui.runtime_health.v1` — 감독기가 적은 값 그대로), 그 모델을 받지 못함
 *  - ui.safety.v1: 경보 · 표면 스냅샷(LIVE 외 전부, §14) · 값을 모름(null — KILL·진입 정지·모드·env·주문 능력·대기 제어 요청)
 *    · 최상위 blank_reason(위 항목이 설명하지 못할 때 한 건) · 조치 요청
 * 심각도 어휘는 §14 에 닫혀 있지 않아 색으로 등급을 나누지 않고 원문을 적는다.
 * 확인(ack)은 이 브라우저에만 기록한다 — §14 에 확인 쓰기 경로가 없다(쓰기 0). 경보·조치 요청은 발생 단위
 * (경보 = code + as_of, 조치 요청 = id + since)로 기록해 새로 생기면 다시 점멸하고, 안전 조회 모델을 받을 때 지금 없는 기록은 지운다.
 */
import { NO_REASON, reasonText } from '../blank';
import { say } from '../glossary';
import { desk } from '../data/client.svelte';
import { snapshotLive, type HealthEnvelope, type SafetyData, type SafetyEnvelope } from '../data/contracts';
import { STREAM_DOWN_CAUTION_MS, currentError, describeError, type FetchError, type TopicId, type TopicState, type WsState } from '../data/protocol';
import { kstStamp } from '../format';
import { now } from '../now.svelte';
import { readJson, writeJson } from '../storage';
import { registryFailure } from '../reasons.svelte';
import type { RuntimeHealthEnvelope } from '../data/runtime';
import { processItems } from './processCaution';
import { requestTitle } from './requestTitle';
import { systemWords } from '../pages/system/words';

export type CautionKind = 'connection' | 'stream' | 'server' | 'process' | 'alert' | 'snapshot' | 'unknown' | 'request';

export interface CautionItem {
  key: string;
  kind: CautionKind;
  title: string;
  detail: string | null;
  severity: string | null;
  since: string | null;
  /** [다시 시도] 로 즉시 다시 물을 주제(안전 조회 실패 = safety · health 실패·임포터 = health). */
  retry: TopicId | null;
}

export interface CautionView {
  /** unknown = 아직 안전 조회 모델을 못 받았고 다른 관측도 없음. */
  status: 'unknown' | 'nominal' | 'caution';
  items: CautionItem[];
  /** 조회 실패 중이라 항목 일부가 마지막 수신값인지. */
  lastKnown: boolean;
  env: SafetyEnvelope | null;
}

function connectionTitle(error: FetchError): string {
  switch (error.kind) {
    case 'network':
      return '데스크 서버에 연결하지 못함';
    case 'timeout':
      return '데스크 서버 응답 없음(시간 초과)';
    case 'not_found':
      return '데스크 서버가 운용 상태 조회를 지원하지 않음';
    case 'contract':
      return '운용 상태 응답 형식이 맞지 않음';
    case 'parse':
      return '운용 상태 응답을 읽지 못함';
    case 'worker':
      return '화면 자료 처리 오류';
    default:
      return '데스크 서버 오류';
  }
}

/** 변경 스트림이 5초 넘게 붙어 있지 않은지(FIXTURE 의 비활성 스트림은 해당 없음 — downSince = null). */
export function streamDown(ws: WsState, nowMs: number): boolean {
  return ws.downSince !== null && nowMs - ws.downSince > STREAM_DOWN_CAUTION_MS;
}

function streamItem(ws: WsState): CautionItem {
  const since = ws.downSince !== null ? new Date(ws.downSince).toISOString() : null;
  return {
    key: 'stream:down',
    kind: 'stream',
    title: '변경 스트림 끊김 — 값이 멈춰 있을 수 있음',
    detail: `${ws.reason ?? '연결 중'}${since ? ` · ${kstStamp(since)}부터` : ''} · 다시 붙을 때까지 15초마다 직접 조회`,
    severity: null,
    since,
    retry: null,
  };
}

/** 표면 서버(ui.health.v1): 조회 실패 · 임포터 정지 · 임포터 상태 미상. 아직 한 번도 못 받았으면 없음. */
function serverItems(health: TopicState<HealthEnvelope>): CautionItem[] {
  const error = currentError(health);
  if (error) {
    return [
      {
        key: `health:${error.kind}`,
        kind: 'server',
        title: '데스크 서버 상태 조회 실패',
        detail: describeError(error),
        severity: null,
        since: null,
        retry: 'health',
      },
    ];
  }
  const data = health.env?.data;
  if (!data) return [];
  const imp = data.importer;
  if (imp !== null && imp.alive === true) return [];
  if (imp !== null && imp.alive === false) {
    return [
      {
        key: 'importer:stopped',
        kind: 'server',
        title: '화면 자료 갱신 멈춤',
        detail: imp.last_tick_at ? `마지막 갱신 ${kstStamp(imp.last_tick_at)}` : (imp.blank_reason ?? '마지막 갱신 시각 없음'),
        severity: null,
        since: imp.last_tick_at,
        retry: 'health',
      },
    ];
  }
  return [
    {
      key: 'importer:unknown',
      kind: 'server',
      title: imp === null ? '화면 자료 갱신 기록 없음' : '화면 자료 갱신 상태를 받지 못함',
      detail: reasonText(imp?.blank_reason ?? data.blank_reason),
      severity: null,
      since: null,
      retry: 'health',
    },
  ];
}

/** 러너 시스템 모델(`ui.runtime_health.v1`)의 프로세스 항목 — 못 받았으면 그렇다고 한 건, 아직 요청 전이면 없음. */
function systemItems(system: TopicState<RuntimeHealthEnvelope> | null): CautionItem[] {
  if (system === null) return [];
  const error = currentError(system);
  const items = system.env ? processItems(system.env.data) : [];
  if (error) {
    items.unshift({
      key: `system:${error.kind}`,
      kind: 'process',
      title: system.env ? '프로세스 상태를 다시 받지 못함 — 아래는 마지막으로 받은 값' : '프로세스 상태를 받지 못함',
      detail: describeError(error),
      severity: null,
      since: null,
      retry: 'runtimeSystem',
    });
  }
  return items;
}

/** 값을 모름(null) — 경로 불일치 등으로 백엔드가 null + 사유를 보냈을 때 "정상"으로 보이지 않게 한 건씩. */
function unknownItems(data: SafetyData): CautionItem[] {
  const out: CautionItem[] = [];
  const add = (field: string, title: string, reason: string | null) =>
    out.push({
      key: `null:${field}`,
      kind: 'unknown',
      title,
      detail: reasonText(reason ?? data.blank_reason),
      severity: null,
      since: null,
      retry: null,
    });
  if (data.kill === null || data.kill.active === null) add('kill', '긴급 정지 상태를 받지 못함', data.kill?.blank_reason ?? null);
  if (data.entry === null || data.entry.paused === null) add('entry', '진입 정지 여부를 받지 못함', data.entry?.blank_reason ?? null);
  if (data.mode === null) add('mode', '운용 모드를 받지 못함', data.mode_blank_reason);
  if (data.env === null) add('env', '실행 환경을 받지 못함', null);
  if (data.order_capability === null) add('order_capability', '주문 가능 여부를 받지 못함', null);
  if (data.pending_control_requests === null) add('pending', '대기 중인 제어 요청 수를 받지 못함', null);
  return out;
}

/**
 * 주의 띠에 올리는 항목인가(2026-10-14 개편 D5 가 — 명세 https://claude.ai/artifact/UpbAF6z6nDkY8Xj8bUehT2 문제 12):
 * 띠는 매매와 화면 값의 신선도에 걸린 것만 — 서버 연결 끊김 · 실시간 스트림 끊김 · 화면 데이터 낡음 · 심각도 '위험' 경보.
 * 그 밖(정보성 경보, 서버 건강 세부, 조치 요청)은 상단 바 마스터 경보(!)·요청 수로만 — 누르면 같은 주의 목록.
 * 항목을 지우지 않는다: 띠에 올릴지만 가른다.
 */
export function onBand(item: CautionItem): boolean {
  if (item.kind === 'connection' || item.kind === 'stream') return true;
  // 멈춘 프로세스(러너 · 집행기 · 시세 수집기)는 값이 멈춘 것과 같다 — 띠에.
  if (item.kind === 'process') return item.severity === 'critical';
  if (item.kind === 'snapshot') return true;
  return item.kind === 'alert' && item.severity === 'critical';
}

export function deriveCaution(
  state: TopicState<SafetyEnvelope>,
  health: TopicState<HealthEnvelope>,
  ws: WsState,
  streamIsDown: boolean,
  registryFailed: string | null = null,
  system: TopicState<RuntimeHealthEnvelope> | null = null,
): CautionView {
  const env = state.env;
  const items: CautionItem[] = [];
  // 스트림 끊김이 먼저 — 끊긴 뒤 15초 주기 조회가 실패해도 주의 띠 첫 줄은 "값이 멈춰 있을 수 있음"이다(§14).
  if (streamIsDown) items.push(streamItem(ws));
  if (state.kind === 'error') {
    items.push({
      key: `conn:${state.error.kind}`,
      kind: 'connection',
      title: connectionTitle(state.error),
      detail: describeError(state.error),
      severity: null,
      since: null,
      retry: 'safety',
    });
  }
  items.push(...serverItems(health));
  items.push(...systemItems(system));
  if (registryFailed !== null) {
    items.push({
      key: 'registry:failed',
      kind: 'server',
      title: '사유 사전을 받지 못함 — 사유가 원 코드로 보임',
      detail: registryFailed,
      severity: null,
      since: null,
      retry: null,
    });
  }
  if (!env) {
    return { status: items.length ? 'caution' : 'unknown', items, lastKnown: false, env: null };
  }
  const data = env.data;
  for (const alert of data.alerts) {
    items.push({
      // 발생 id(§15 D12)가 있으면 그것이 [확인] 키 — export 가 새로 나와도 같은 발생이면 다시 점멸하지 않는다.
      key: alert.id !== null ? `alert:${alert.id}` : `alert:${alert.code}@${alert.as_of ?? '-'}`,
      kind: 'alert',
      title: say('alert', alert.code, alert.code),
      // 서버 문장 안 개발 이름(KILL 사유의 operator:dashboard 등)은 말로 — 경보 띠 · 주의 목록이 같이 읽는다.
      detail: alert.detail === null ? null : systemWords(alert.detail).text,
      severity: alert.severity,
      since: alert.onset ?? alert.as_of,
      retry: null,
    });
  }
  const snap = data.surface_snapshot;
  if (snap === null) {
    items.push({
      key: 'snapshot:none',
      kind: 'snapshot',
      title: '화면 자료 시각 정보 없음',
      detail: reasonText(data.blank_reason),
      severity: null,
      since: null,
      retry: null,
    });
  } else if (!snapshotLive(snap)) {
    items.push({
      key: `snapshot:${snap.status ?? 'null'}`,
      kind: 'snapshot',
      title: `화면 데이터 ${snap.status ? say('status', snap.status, snap.status) : '상태 값 없음'}`,
      detail: snap.blank_reason ?? (snap.as_of ? `기준 ${kstStamp(snap.as_of)}` : snap.status ? null : NO_REASON),
      severity: null,
      since: snap.as_of,
      retry: null,
    });
  }
  const unknown = unknownItems(data);
  items.push(...unknown);
  // 최상위 사유는 표면 스냅샷 낡음(위 스냅샷 항목과 같은 문장)이나 값 미상 항목이 설명한다 — 그 밖의 사유면 한 건.
  const staleOnly = snap !== null && snap.status === 'STALE' && data.blank_reason === `화면 데이터 낡음 — ${snap.blank_reason}`;
  if (data.blank_reason !== null && !staleOnly && unknown.length === 0) {
    items.push({
      key: 'safety:blank',
      kind: 'unknown',
      title: '운용 상태 일부가 비어 있음',
      detail: data.blank_reason,
      severity: null,
      since: null,
      retry: null,
    });
  }
  const owner = data.owner_requests;
  (owner?.items ?? []).forEach((req, i) => {
    items.push({
      key: `req:${req.id ?? `#${i}`}@${req.since ?? '-'}`,
      kind: 'request',
      title: requestTitle(req.id, req.title) ?? `제목 없음 — ${reasonText(owner?.blank_reason)}`,
      detail: null,
      severity: req.severity,
      since: req.since,
      retry: null,
    });
  });
  return { status: items.length ? 'caution' : 'nominal', items, lastKnown: state.kind === 'error', env };
}

function isStringArray(value: unknown): value is string[] {
  return Array.isArray(value) && value.every((v) => typeof v === 'string');
}

class CautionState {
  acked = $state.raw<ReadonlySet<string>>(new Set(readJson('ack', isStringArray) ?? []));
  /** 스트림 끊김 판정(5초)은 1초 박자로만 바뀌는 불리언 — 목록 전체를 매초 다시 만들지 않는다. */
  private down = $derived(streamDown(desk.ws, now.ms));
  view = $derived(deriveCaution(desk.safety, desk.health, desk.ws, this.down, registryFailure(), desk.runtimeSystem));
  unacked = $derived(this.view.items.filter((i) => !this.acked.has(i.key)));
  /** 띠에 올리는 항목(D5 가) — 없으면 띠를 그리지 않는다. */
  band = $derived(this.view.items.filter(onBand));
  /** 마스터 경보 램프: 정상 = 꺼짐 · 미확인 = 호박 점멸 · 확인 뒤 = 고정 호박. */
  lamp = $derived<'unknown' | 'off' | 'blink' | 'steady'>(
    this.view.status === 'unknown' ? 'unknown' : this.view.status === 'nominal' ? 'off' : this.unacked.length ? 'blink' : 'steady',
  );

  acknowledge(): void {
    this.acked = new Set(this.view.items.map((i) => i.key));
    writeJson('ack', [...this.acked]);
  }

  /**
   * 지금 목록에 없는 확인 기록을 지운다 — 같은 발생이 다시 생기면 다시 점멸한다.
   * 안전 조회 모델을 아직 못 받았으면(연결 오류·서버 항목만 있는 상태) 경보가 "해소"된 것이 아니므로 지우지 않는다.
   */
  prune(items: CautionItem[]): void {
    if (this.view.env === null) return;
    const live = new Set(items.map((i) => i.key));
    const kept = [...this.acked].filter((k) => live.has(k));
    if (kept.length !== this.acked.size) {
      this.acked = new Set(kept);
      writeJson('ack', kept);
    }
  }
}

export const caution = new CautionState();
