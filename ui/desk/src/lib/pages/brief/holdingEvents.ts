/**
 * 브리핑 G 보유 칸의 "보유 일정" — 러너 `ui.runtime_holding_events.v1`(data/holdingEvents.ts)을 옮기기만 한다.
 * - 종목 옆 표지 = 서버 행 그대로: 오늘 실적(서버 `earnings_today` — 패턴 추정만) · 다가오는 실적일(캘린더 행, `basis` 라벨 보존) ·
 *   거래정지 · 관리종목(KIS 상태 사유 원문). 표지를 새로 판정하지 않는다(날짜 비교는 서버 거래일 기준의 "지난 날 빼기"뿐).
 * - 보유를 못 읽었으면(러너 미가동 등) 표지 없이 서버 사유 한 줄. "일정 없음"으로 보이지 않는다.
 * - LIVE · EMPTY 가 아닌 축(원천 없음·미지원·낡음·일부·손상)은 사유를 모아 한 표지로 — 표지 글자는 상태 사전, 사유는 서버 원문.
 */
import { say } from '../../glossary';
import type { AxisStatus, HoldingEventAxisKey, HoldingEventsData } from '../../data/holdingEvents';
import { HOLDING_EVENT_AXES } from '../../data/holdingEvents';

/** 축 이름(화면 말). */
export const AXIS_LABEL: Record<HoldingEventAxisKey, string> = {
  ex_dividend: '배당락',
  management_designation: '관리종목',
  trading_halt: '거래정지',
  earnings: '실적일',
  accumulate_review: '재평가 기한',
};

/** 실적 행 `basis` → 화면 말(생산자 라벨: DART 공시 패턴 역산 = 추정 · 법정 기한 = 날짜가 아니라 마감). */
const BASIS_LABEL: Record<string, string> = { pattern: '추정', statutory: '법정 기한' };

export interface EventTag {
  kind: 'earnings_today' | 'earnings' | 'trading_halt' | 'management_designation';
  text: string;
  tip: string;
}

export interface AxisNote {
  axis: HoldingEventAxisKey;
  status: AxisStatus;
  line: string;
}

export type HoldingEventsView =
  | { state: 'unread'; reason: string }
  | { state: 'ready'; tags: Map<string, EventTag[]>; notes: AxisNote[]; tone: 'muted' | 'warn' | 'crit' };

const WARN: readonly AxisStatus[] = ['STALE', 'DEGRADED', 'PARTIAL'];

function mmdd(date: string): string {
  return date.slice(5);
}

function push(tags: Map<string, EventTag[]>, symbol: string, tag: EventTag): void {
  const list = tags.get(symbol);
  if (list) list.push(tag);
  else tags.set(symbol, [tag]);
}

/** 서버 모델 → 종목별 표지 · 축 공백. 보유를 모르면 사유 한 줄. */
export function holdingEventsView(d: HoldingEventsData): HoldingEventsView {
  if (d.holdings === null) {
    return { state: 'unread', reason: d.holdings_blank_reason ?? d.holdings_source.blank_reason ?? `러너 보유 판독 상태 ${d.holdings_status}` };
  }
  const tags = new Map<string, EventTag[]>();
  const today = new Set(d.earnings_today ?? []);
  const earnings = d.axes.earnings;
  for (const symbol of today) {
    const row = earnings.rows?.find((r) => r.symbol === symbol && r.date === d.trading_date) ?? null;
    const samples = row?.n_samples != null ? ` · 표본 ${row.n_samples}` : '';
    push(tags, symbol, { kind: 'earnings_today', text: '오늘 실적(추정)', tip: `실적 발표 추정일 = 오늘 ${d.trading_date ?? ''}(과거 공시 패턴${samples})` });
  }
  // 다가오는 실적일 — 종목마다 가장 이른 것 하나(서버가 날짜순으로 싣는다). 오늘 표지가 있으면 겹쳐 싣지 않는다.
  for (const row of earnings.rows ?? []) {
    if (row.date === null || today.has(row.symbol) || tags.get(row.symbol)?.some((t) => t.kind === 'earnings')) continue;
    if (d.trading_date !== null && row.date < d.trading_date) continue;
    const basis = row.basis ? (BASIS_LABEL[row.basis] ?? row.basis) : '근거 미상';
    const deadline = row.deadline ? ` · 법정 마감 ${row.deadline}` : '';
    const samples = row.n_samples != null ? ` · 표본 ${row.n_samples}` : '';
    push(tags, row.symbol, { kind: 'earnings', text: `실적 ${mmdd(row.date)}(${basis})`, tip: `실적일 ${row.date} — ${basis}${samples}${deadline}` });
  }
  for (const axis of ['trading_halt', 'management_designation'] as const) {
    for (const row of d.axes[axis].rows ?? []) push(tags, row.symbol, { kind: axis, text: AXIS_LABEL[axis], tip: `${AXIS_LABEL[axis]} — ${row.reason}` });
  }
  const notes: AxisNote[] = [];
  for (const axis of HOLDING_EVENT_AXES) {
    const a = d.axes[axis];
    if ((a.status === 'LIVE' || a.status === 'EMPTY') && a.blank_reason === null) continue;
    const why = a.blank_reason ?? a.error ?? '사유 미제공';
    const word = a.status === 'LIVE' ? '' : ` ${say('status', a.status)}`;
    notes.push({ axis, status: a.status, line: `${AXIS_LABEL[axis]}${word} — ${why}` });
  }
  const tone = notes.some((n) => n.status === 'BROKEN') ? 'crit' : notes.some((n) => WARN.includes(n.status)) ? 'warn' : 'muted';
  return { state: 'ready', tags, notes, tone };
}
