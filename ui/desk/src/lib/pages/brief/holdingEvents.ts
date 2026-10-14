/**
 * 브리핑 G 보유 칸의 "보유 일정" — 러너 `ui.runtime_holding_events.v1`(data/holdingEvents.ts)을 옮기기만 한다.
 * - 종목 옆 표지 = 서버 행 그대로: 오늘 실적(서버 `earnings_today` — 패턴 추정만) · 다가오는 실적일(캘린더 행, `basis` 라벨 보존) ·
 *   거래정지 · 관리종목(KIS 상태 사유 원문) · 배당락(기업행위 원장 — 오늘 배당락은 서버 `ex_today`, 그 밖은 서버 창 안의 행:
 *   배당락일과 그 근거 · 기준일 · 1주당 배당금 · 원천 일치/충돌). 표지를 새로 판정하지 않는다(날짜 비교는 서버 거래일 기준의
 *   "지났는지"뿐).
 * - 보유를 못 읽었으면(러너 미가동 등) 표지 없이 서버 사유 한 줄. "일정 없음"으로 보이지 않는다.
 * - LIVE · EMPTY 가 아닌 축(원천 없음·미지원·낡음·일부·손상)은 사유를 모아 한 표지로 — 표지 글자는 상태 사전, 사유는 서버 원문.
 *   실적일 축의 제출일 없는 보유 종목은 종목마다 서버 원인(사유 레지스트리 말)을 붙인다.
 */
import { NO_REASON } from '../../blank';
import { say } from '../../glossary';
import { reasonTerm } from '../../reasons.svelte';
import type { AxisStatus, ExDividendRow, HoldingEventAxisKey, HoldingEventsData } from '../../data/holdingEvents';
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
  kind: 'earnings_today' | 'earnings' | 'trading_halt' | 'management_designation' | 'ex_dividend_today' | 'ex_dividend';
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

/** 배당 한 건의 설명 — 서버 값만 말로(근거·원천은 사전). */
function dividendTip(row: ExDividendRow): string {
  const parts: string[] = [];
  parts.push(row.ex_date === null ? '배당락일 미정' : `배당락 ${row.ex_date}(${say('exDividendBasis', row.ex_date_basis)})`);
  if (row.record_date !== null) parts.push(`기준일 ${row.record_date}`);
  parts.push(row.cash_per_share === null ? '1주당 배당금 미정' : `1주당 ${row.cash_per_share} ${row.currency ?? ''}`.trimEnd());
  const sources = row.sources.map((s) => say('dividendSource', s)).join(' · ');
  if (row.agreement === 'CONFLICTED') {
    const fields = row.conflict_fields.map((f) => say('exDividendField', f)).join(' · ');
    parts.push(`${say('exDividendAgreement', row.agreement)}: ${fields} — ${sources}`);
  } else {
    parts.push(`${say('exDividendAgreement', row.agreement)} — ${sources}`);
  }
  if (row.blank_reason !== null) parts.push(row.blank_reason);
  return parts.join(' · ');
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
    const basis = row.basis ? (BASIS_LABEL[row.basis] ?? row.basis) : `근거 — ${NO_REASON}`;
    const deadline = row.deadline ? ` · 법정 마감 ${row.deadline}` : '';
    const samples = row.n_samples != null ? ` · 표본 ${row.n_samples}` : '';
    push(tags, row.symbol, { kind: 'earnings', text: `실적 ${mmdd(row.date)}(${basis})`, tip: `실적일 ${row.date} — ${basis}${samples}${deadline}` });
  }
  // 배당락 — 오늘이면 '오늘 배당락'(그날 시가 하락이 알려진 사건으로 읽히게), 그 밖은 서버 창 안의 날짜·충돌을 말로.
  const exToday = new Set(d.axes.ex_dividend.ex_today);
  for (const row of d.axes.ex_dividend.rows ?? []) {
    const conflicted = row.agreement === 'CONFLICTED' ? ' · 원천끼리 다름' : '';
    if (exToday.has(row.symbol) && row.ex_date === d.trading_date) {
      push(tags, row.symbol, { kind: 'ex_dividend_today', text: `오늘 배당락${conflicted}`, tip: dividendTip(row) });
    } else if (row.ex_date === null) {
      push(tags, row.symbol, { kind: 'ex_dividend', text: `배당락일 미정${conflicted}`, tip: dividendTip(row) });
    } else {
      const past = d.trading_date !== null && row.ex_date < d.trading_date ? ' 지남' : '';
      push(tags, row.symbol, { kind: 'ex_dividend', text: `배당락 ${mmdd(row.ex_date)}${past}${conflicted}`, tip: dividendTip(row) });
    }
  }
  for (const axis of ['trading_halt', 'management_designation'] as const) {
    for (const row of d.axes[axis].rows ?? []) push(tags, row.symbol, { kind: axis, text: AXIS_LABEL[axis], tip: `${AXIS_LABEL[axis]} — ${row.reason}` });
  }
  const notes: AxisNote[] = [];
  for (const axis of HOLDING_EVENT_AXES) {
    const a = d.axes[axis];
    if ((a.status === 'LIVE' || a.status === 'EMPTY') && a.blank_reason === null) continue;
    let why = a.blank_reason ?? a.error ?? NO_REASON;
    if (axis === 'ex_dividend' && d.axes.ex_dividend.symbols_without_ledger_rows.length > 0) {
      why += ` (원장에 배당 행이 없는 보유: ${d.axes.ex_dividend.symbols_without_ledger_rows.join(', ')})`;
    }
    const causes = axis === 'earnings' ? Object.entries(d.axes.earnings.uncovered_causes) : [];
    if (causes.length > 0) why += ` (${causes.map(([symbol, ref]) => `${symbol} ${reasonTerm(ref).text}`).join(' · ')})`;
    const word = a.status === 'LIVE' ? '' : ` ${say('status', a.status)}`;
    notes.push({ axis, status: a.status, line: `${AXIS_LABEL[axis]}${word} — ${why}` });
  }
  const tone = notes.some((n) => n.status === 'BROKEN') ? 'crit' : notes.some((n) => WARN.includes(n.status)) ? 'warn' : 'muted';
  return { state: 'ready', tags, notes, tone };
}
