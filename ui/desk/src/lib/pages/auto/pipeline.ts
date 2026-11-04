/**
 * 자동매매 › 후보의 진행 단계 머리 · 빈 표 문장(OVERHAUL-1103 O-23, 정민님 2026-11-04 08:00 "장전이라 후보가 없으면 이렇게 뜨나? 그러면
 * 응답없음이 아니라 아직 오늘 후보 검색 안함. n시n분에 후보 스캔 예정, 스캔중, 이런식으로 떠야하지 않아?").
 *
 * - 장부를 읽는 동안 · 늦거나 실패할 때(`feedLine`): "읽는 중 · n초" → "서버 응답 지연 — n초째 · 자동 재시도" — 맨 "응답 없음" 은 쓰지 않는다.
 * - 장부가 온 뒤(`pipelineLine`): 서버 `pipeline` 단계(후보 스캔 · AI 선정 · 장전 일괄) 그대로 — "오늘(11-04) 후보 스캔 전 · 08:15 스캔 예정" ·
 *   "후보 스캔 중 (08:15 시작)" · "AI 선정 08:33 예정" · "장전 주문 08:45". 시각 · 상태는 서버가 각 기록(작업 스케줄러 정의 · 아침 사슬
 *   기록 · AI 선정 저장소 · 러너 규칙)에서 읽은 값이고, 화면은 고르고 말로 옮길 뿐(새 시각을 만들지 않는다).
 * - 전날 마감 뒤 준비된 카드 행이 있으면 "스캔 전" 이어도 표가 비지 않는다 — 머리에 "전날 준비 카드 N" 을 같이 적어 "스캔 전" 을 빈 장부로
 *   읽지 않게 한다.
 */
import type { AiPipelineStepRow, AiSelectionData } from '../../data/aiSelection';
import type { FetchError } from '../../data/protocol';
import { kstHm } from '../../format';

/**
 * `ui.runtime_auto.v1` `unattributed`(plan/UI.md §16)이 무엇인지 — 그 칸의 정의 그대로(화면이 새 판정을 만들지 않는다): 러너의 열린 후보 중 배포
 * 설정 종목 지도(`--shadow-config` `instruments[]`)에 없는 종목 위의 것. 11-04 "시장을 정하지 못한 후보 7건" 이 무엇인지 아무 말도 없던 것(O-23).
 */
export const UNATTRIBUTED_WHY =
  '러너의 열린 후보가 배포 설정 종목 지도(--shadow-config instruments[])에 없는 종목 위에 있음 — 데스크는 시장을 추정하지 않아 어느 시장 판의 수에도 넣지 않고 두 시장 판에 같은 줄로 보임';

/** 첫 답 · 재시도 답을 기다린 시간이 이만큼 넘거나 한 번이라도 실패하면 "읽는 중" 이 아니라 "서버 응답 지연"(데스크 요청 제한 10초). */
export const SLOW_AFTER_MS = 10_000;

/** 장부 요청 상태 — `AiSelectionFeed` 가 쥔 값만. */
export interface FeedClock {
  /** 지금 요청이 나가 있는지. */
  pending: boolean;
  /** 좋은 답을 기다리기 시작한 시각(이번 연속 대기의 첫 요청, ms) — 답을 받으면 null. */
  waitingSince: number | null;
  /** 마지막 요청의 오류(직전 답이 있어도 남는다). */
  error: FetchError | null;
  /** 자동 재시도 예약 시각(ms). */
  retryAt: number | null;
}

export type FeedLine = { tone: 'muted' | 'warn'; text: string; tip: string | null } | null;

/** 장부를 기다리는 동안의 한 줄 — 답이 없거나(첫 읽기) 갱신이 늦을 때. 기다리는 것이 없으면 null. */
export function feedLine(f: FeedClock, nowMs: number): FeedLine {
  if (f.waitingSince === null) return null;
  const sec = Math.max(0, Math.floor((nowMs - f.waitingSince) / 1000));
  if (f.error === null && nowMs - f.waitingSince < SLOW_AFTER_MS) {
    return { tone: 'muted', text: `읽는 중 · ${sec}초`, tip: '후보 장부(ui.ai_selection.v1)를 서버에서 읽는 중' };
  }
  const retry = f.pending ? '다시 읽는 중' : f.retryAt !== null ? `자동 재시도 ${Math.max(0, Math.ceil((f.retryAt - nowMs) / 1000))}초 뒤` : '자동 재시도';
  return {
    tone: 'warn',
    text: `서버 응답 지연 — ${sec}초째 · ${retry}`,
    tip: f.error ? `${f.error.status ?? f.error.kind} — ${f.error.message}` : `요청이 ${Math.round(SLOW_AFTER_MS / 1000)}초 넘게 걸리는 중`,
  };
}

/** `MM-DD`. */
const md = (date: string) => `${date.slice(5, 7)}-${date.slice(8, 10)}`;

function hm(iso: string | null, nowMs: number): string | null {
  return iso ? kstHm(iso, nowMs) : null;
}

function stepOf(d: AiSelectionData, step: AiPipelineStepRow['step']): AiPipelineStepRow | null {
  return d.pipeline?.steps.find((s) => s.step === step) ?? null;
}

/** 한 단계 말 — 상태와 서버 시각만으로. */
function scanText(s: AiPipelineStepRow, day: string, nowMs: number): string {
  const at = hm(s.scheduled[0] ?? null, nowMs);
  switch (s.state) {
    case 'BEFORE':
      return (at ?? hm(s.next_at, nowMs)) ? `${day} 후보 스캔 전 · ${at ?? hm(s.next_at, nowMs)} 스캔 예정` : `${day} 후보 스캔 전 — ${s.schedule_why ?? s.next_at_blank_reason ?? '서버가 예약 시각을 보내지 않음'}`;
    case 'RUNNING':
      return `후보 스캔 중${s.started_at ? ` (${hm(s.started_at, nowMs)} 시작${s.detail ? ` · ${s.detail}` : ''})` : s.detail ? ` (${s.detail})` : ''}`;
    case 'DONE':
      return `후보 스캔 ${hm(s.done_at, nowMs) ?? ''} 끝남`.replace('  ', ' ');
    case 'WAITING':
      return `후보 스캔 대기 — 전 세션 일봉이 아직 안 나옴${s.next_at ? ` · ${hm(s.next_at, nowMs)} 다시` : ''}`;
    case 'FAILED':
      return `후보 스캔 실패${s.detail ? ` — ${s.detail}` : ''}`;
    case 'NOT_RUN':
      return `${day} 후보 스캔 ${at ?? ''} 예정이었으나 기록 없음`.replace('  ', ' ');
    case 'NONE':
      return `${day} 후보 스캔 예약 없음`;
    default:
      return '후보 스캔 기록을 읽지 못함';
  }
}

function aiText(s: AiPipelineStepRow, nowMs: number): string {
  const at = hm(s.scheduled[0] ?? null, nowMs) ?? hm(s.next_at, nowMs);
  switch (s.state) {
    case 'BEFORE':
      return at ? `AI 선정 ${at} 예정` : `AI 선정 전 — ${s.schedule_why ?? s.next_at_blank_reason ?? '서버가 예약 시각을 보내지 않음'}`;
    case 'RUNNING':
      return s.started_at ? `AI 선정 중 (${hm(s.started_at, nowMs)} 시작)` : 'AI 선정 중';
    case 'DONE':
      return `AI 선정 ${hm(s.done_at, nowMs) ?? ''} 끝남`.replace('  ', ' ');
    case 'FAILED':
      return `AI 선정 실패${s.done_at ? ` (${hm(s.done_at, nowMs)})` : ''}`;
    case 'STALLED':
      return `AI 선정 멈춤 (${hm(s.started_at, nowMs) ?? ''} 시작 · 끝 기록 없음)`;
    case 'NOT_RUN':
      return `AI 선정 ${at ?? ''} 예정이었으나 실행 기록 없음`.replace('  ', ' ');
    case 'NONE':
      return 'AI 선정 예약 없음';
    default:
      return 'AI 선정 상태를 읽지 못함';
  }
}

function batchText(s: AiPipelineStepRow, nowMs: number): string | null {
  const at = hm(s.scheduled[0] ?? null, nowMs);
  if (s.state === 'BEFORE' && at) return `장전 주문 ${at}`;
  if (s.state === 'DONE' && at) return `장전 주문 ${at} 지남`;
  return null;
}

export interface PipelinePart {
  key: 'cards' | 'SCAN' | 'AI' | 'BATCH';
  text: string;
  tone: 'muted' | 'run' | 'warn';
  tip: string | null;
}

/**
 * 진행 단계 머리의 장전 흐름 — 장부의 `pipeline` 이 있을 때만(옛 서버 = 빈 목록). 지금 시장의 오늘 세션이면 "오늘(MM-DD)", 다른 세션이면 "MM-DD 세션".
 * `today` = 시장 현지 날짜(YYYY-MM-DD).
 */
export function pipelineLine(d: AiSelectionData, today: string, nowMs: number): PipelinePart[] {
  const p = d.pipeline;
  if (!p) return [];
  const day = p.session === today ? `오늘(${md(p.session)})` : `${md(p.session)} 세션`;
  const out: PipelinePart[] = [];
  const scan = stepOf(d, 'SCAN');
  const ai = stepOf(d, 'AI');
  const batch = stepOf(d, 'BATCH');
  // 아침 스캔 전인데 카드 행이 이미 있으면 전날 마감 뒤 준비분 — "스캔 전" 을 빈 장부로 읽지 않게.
  if (scan && scan.state !== 'DONE' && (p.cards.rows ?? 0) > 0) {
    out.push({
      key: 'cards',
      text: `준비 카드 ${p.cards.rows}`,
      tone: 'muted',
      tip: `러너 카드 행 ${p.cards.rows}개${p.cards.last_at ? ` · 마지막 갱신 ${hm(p.cards.last_at, nowMs)}` : ''} — 아침 스캔이 다시 고친다`,
    });
  }
  if (scan) {
    out.push({
      key: 'SCAN',
      text: scanText(scan, day, nowMs),
      tone: scan.state === 'RUNNING' ? 'run' : scan.state === 'FAILED' || scan.state === 'NOT_RUN' || scan.state === 'UNKNOWN' ? 'warn' : 'muted',
      tip: [scan.schedule_why, scan.next_at ? `다음 예약 ${hm(scan.next_at, nowMs)}` : scan.next_at_blank_reason].filter(Boolean).join(' · ') || null,
    });
  }
  if (ai) {
    out.push({
      key: 'AI',
      text: aiText(ai, nowMs),
      tone: ai.state === 'RUNNING' ? 'run' : ai.state === 'FAILED' || ai.state === 'NOT_RUN' || ai.state === 'STALLED' ? 'warn' : 'muted',
      tip: [ai.status ? `실행 ${ai.status}` : null, ai.schedule_why, ai.next_at ? `다음 예약 ${hm(ai.next_at, nowMs)}` : null].filter(Boolean).join(' · ') || null,
    });
  }
  if (batch) {
    const text = batchText(batch, nowMs);
    if (text) out.push({ key: 'BATCH', text, tone: 'muted', tip: batch.rule });
  }
  return out;
}

/**
 * 후보 탭이 비었을 때 그 까닭 — ATR 장부를 만드는 중이면 그것, 오늘 세션의 스캔 · AI 가 아직이면 그 단계(예정 · 도는 중), 아니면 null(화면의 평소 말).
 */
export function emptyReason(d: AiSelectionData, tab: 'CAND' | 'WATCH', today: string, nowMs: number): string | null {
  if (tab === 'CAND' && d.atr_book?.status === 'BUILDING') return 'ATR 계산 중 — 일봉 장부를 만드는 중, 잠시 뒤 다시 읽음';
  const p = d.pipeline;
  if (!p) return null;
  const day = p.session === today ? `오늘(${md(p.session)})` : `${md(p.session)} 세션`;
  const scan = stepOf(d, 'SCAN');
  const ai = stepOf(d, 'AI');
  const parts: string[] = [];
  if (scan && scan.state !== 'DONE') parts.push(scanText(scan, day, nowMs));
  if (ai && (ai.state === 'BEFORE' || ai.state === 'RUNNING')) parts.push(aiText(ai, nowMs));
  return parts.length ? parts.join(' · ') : null;
}
