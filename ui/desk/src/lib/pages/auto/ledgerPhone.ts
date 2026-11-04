/**
 * 폰 주문 · 체결 기록 묶음(10-27 폰 시안, 정민님 "저런느낌좋아"): 체결 89건이 한 건 한 행(68px)으로 9,000px 를 채우던 결함 —
 * SFA 부분 체결 22건이 같은 줄을 되풀이했다. 시각 최근 순 목록에서 **이어지는** 같은 날 · 같은 종목 · 같은 매수/매도 · 같은 목적 ·
 * 같은 결과(매도의 익절 · 본절 · 손절, 11-03) · 같은 가격 출처(체결가 / 주문가)를 한 묶음으로 접는다. 수량은 더하고(글자만), 가격은 같으면 하나 · 다르면 범위로 옮긴다 — 새 값 없음.
 * 날짜 머리는 KST 날짜.
 */
import type { OutcomeWord, PnlCells } from './fillPnl';

/** 묶기 전 한 건(체결 행 · 체결 행 없는 체결 주문 · 주문). */
export interface LedgerItem {
  key: string;
  at: string | null;
  name: string;
  symbol: string | null;
  side: string | null;
  /** 목적 화면 말('—' = 기록 없음). */
  purpose: string;
  /** 수량(주) — 숫자로 못 읽으면 null. */
  qty: number | null;
  /** 주문의 주문 수량(주) — 체결이면 null. */
  ordered?: number | null;
  /** 가격 글자(체결가 · "지정 X" · "시장가"). */
  price: string;
  /** 가격 숫자(범위 계산용 — 체결가만, 주문가 · 시장가는 null). */
  priceNum: number | null;
  /** true = 집행 장부 체결가, false = 주문 가격(체결가 기록 없음). */
  real: boolean;
  /** 주문 상태 코드(주문 목록만). */
  state?: string | null;
  /** 체결 행의 실현손익 칸(체결 목록만 — 체결 행 없는 체결 주문 · 주문은 null). */
  pnl?: PnlCells | null;
  /** 러너 원장이 체결가를 정정한 체결(체결 목록만) — "정정됨" 배지. 수수료만 정정된 체결은 false(`feeRestated`). */
  restated?: boolean;
  /** 수수료만 정정된 체결 — 배지 없이 상세 시트 줄에만 "수수료 정정"(O-29). */
  feeRestated?: boolean;
  /** 매도 체결의 결과(익절 · 본절 · 손절 — 서버 `outcome`) — 매수 · 결과 없는 매도 · 주문은 null. */
  outcome?: OutcomeWord | null;
}

export interface LedgerGroup {
  key: string;
  /** KST 날짜 'YYYY-MM-DD'(시각 없으면 ''). */
  day: string;
  name: string;
  symbol: string | null;
  side: string | null;
  purpose: string;
  /** 묶음의 결과 — 결과가 다른 매도는 같은 묶음이 되지 않는다(본절과 손절을 한 줄로 접지 않는다). */
  outcome: OutcomeWord | null;
  real: boolean;
  /** 최근 순. */
  items: LedgerItem[];
}

/** 시각 최근 순 목록을 이어지는 같은 묶음으로 접는다(순서 유지). */
export function groupRuns(items: readonly LedgerItem[], dayOf: (iso: string) => string): LedgerGroup[] {
  const out: LedgerGroup[] = [];
  for (const it of items) {
    const day = it.at ? dayOf(it.at) : '';
    const last = out.at(-1);
    const outcome = it.outcome ?? null;
    if (last && last.day === day && last.name === it.name && last.side === it.side && last.purpose === it.purpose && last.outcome?.code === outcome?.code && last.real === it.real) {
      last.items.push(it);
      continue;
    }
    out.push({ key: it.key, day, name: it.name, symbol: it.symbol, side: it.side, purpose: it.purpose, outcome, real: it.real, items: [it] });
  }
  return out;
}

/** 앞 원 글자 — 미장 티커(영문 다섯 자 이하)는 그대로, 아니면 이름 첫 글자. */
export function leadOf(name: string, symbol: string | null): string {
  if (symbol && /^[A-Z][A-Z0-9./]{0,4}$/.test(symbol)) return symbol;
  return [...name.trim()][0] ?? '·';
}

/** 묶음 수량 합(주) — 한 건이라도 못 읽으면 null. */
export function qtySum(g: LedgerGroup, pick: (it: LedgerItem) => number | null | undefined = (it) => it.qty): number | null {
  let s = 0;
  for (const it of g.items) {
    const q = pick(it);
    if (q === null || q === undefined || !Number.isFinite(q)) return null;
    s += q;
  }
  return s;
}

/** 묶음 가격 글자 — 하나면 그대로, 체결가가 여러 값이면 "최저~최고", 주문가가 여러 개면 그 말. */
export function priceSpan(g: LedgerGroup, fmt: (n: number) => string): string {
  const texts = [...new Set(g.items.map((it) => it.price))];
  if (texts.length === 1) return texts[0];
  const nums = g.items.map((it) => it.priceNum).filter((n): n is number => n !== null && Number.isFinite(n));
  if (g.real && nums.length === g.items.length) return `${fmt(Math.min(...nums))}~${fmt(Math.max(...nums))}`;
  return '주문가 여러 개';
}

/** 'YYYY-MM-DD' → "10.27 월"(오늘이면 "오늘 · 10.27"). */
export function dayHead(day: string, today: string): string {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(day)) return '시각 없음';
  const [y, m, d] = day.split('-').map(Number);
  const wd = '일월화수목금토'[new Date(Date.UTC(y, m - 1, d)).getUTCDay()];
  const md = `${day.slice(5, 7)}.${day.slice(8, 10)}`;
  return day === today ? `오늘 · ${md} ${wd}` : `${md} ${wd}`;
}
