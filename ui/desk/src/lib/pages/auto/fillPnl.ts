/**
 * 체결 기록의 실현손익 글자(정민님 10-27 "체결 기록이 매도했으면 얼마 수익인지 아니면 손실인지 금액이랑 손익률 퍼센트 보여주면 좋겠네").
 * 값은 서버(`ui.runtime_account.v1` 체결 행의 `realized` · `realized_pct` · `realized_basis` — 러너 로트 원장 재생)가 정한다. 화면은
 * 부호 · 통화 · 자릿수만 붙인다. 이어지는 매도 여러 건을 한 줄로 접은 묶음만 건마다의 값을 더한다: 금액 = Σ 실현손익, 손익률 =
 * Σ 실현손익 ÷ Σ 닫은 주식의 원가 × 100 — 서버가 한 건에 쓰는 같은 식이다(새 판정 없음). 한 건이라도 값이 없으면 묶음 값도 내지 않고
 * 그 건의 사유를 말한다(0 으로 메우지 않는다). 색은 한국 관례 — 이익 빨강 · 손실 파랑.
 */
import { headClause } from '../../blank';
import type { FillRestated, FillRow, SaleOutcome } from '../../data/runtime';
import { say } from '../../glossary';
import { signedText } from './paper';
import { decimalDirection } from './view';

/** 한 건 또는 한 묶음의 실현손익 글자. */
export interface PnlLine {
  /** "+123.45 USD · +5.2%" — 값이 없으면 null. */
  text: string | null;
  tone: 'up' | 'down' | null;
  /** 값이 없는 까닭의 머리(화면 글자) — 값이 있으면 null. */
  why: string | null;
  /** 까닭 전문(툴팁). */
  tip: string | null;
}

/** 실현손익에 쓰는 체결 행의 칸. */
export type PnlCells = Pick<FillRow, 'side' | 'realized' | 'realized_pct' | 'realized_basis' | 'realized_blank_reason' | 'realized_pct_blank_reason'>;

const toneOf = (value: string): 'up' | 'down' | null => {
  const dir = decimalDirection(value);
  return dir === 'up' ? 'up' : dir === 'down' ? 'down' : null;
};

/** 백분율 글자 — `places` 자리, 부호(+ · −), 0 은 부호 없음. */
export function pctText(value: string | number, places: 1 | 2): string {
  const n = typeof value === 'number' ? value : Number(value);
  if (!Number.isFinite(n)) return `${value}%`;
  const body = Math.abs(n).toFixed(places);
  if (Number(body) === 0) return `${body}%`;
  return `${n < 0 ? '−' : '+'}${body}%`;
}

/** 부호 붙은 금액 + 통화("+123.45 USD" · "−12,345원"). */
export function pnlAmount(value: string, currency: string | null): string {
  return signedText(value, currency) ?? value;
}

/** 체결 행 없이 증권사 주문 조회로 체결 수량만 확인한 매도 주문 — 실현손익은 러너 원장의 체결에만 있다. */
export const NO_FILL_ROW_PNL: PnlLine = {
  text: null,
  tone: null,
  why: '체결 기록 없음',
  tip: '체결 기록 없음 — 증권사 주문 조회로 체결 수량만 확인한 주문이라 체결가 · 실현손익을 잇는 체결 행이 없음',
};

/** 서버 사유 문장 → 머리(화면) · 전문(툴팁). */
function whyOf(reason: string | null): { why: string; tip: string | null } {
  const h = headClause(reason);
  return { why: h.head || '실현손익 사유가 오지 않음', tip: h.tip };
}

/** 매도 한 건의 줄 — 매수 · 이 칸이 없는 행(체결 행 없는 체결 주문)은 null(그리지 않는다). */
export function fillPnl(f: PnlCells, currency: string | null): PnlLine | null {
  if (f.side !== 'SELL') return null;
  if (f.realized === null) {
    if (f.realized_blank_reason === null) return null;
    return { text: null, tone: null, ...whyOf(f.realized_blank_reason) };
  }
  const pct = f.realized_pct !== null ? pctText(f.realized_pct, 1) : null;
  return { text: [pnlAmount(f.realized, currency), pct].filter(Boolean).join(' · '), tone: toneOf(f.realized), why: null, tip: pct === null ? f.realized_pct_blank_reason : null };
}

/** 매도 한 건의 결과 말(정민님 2026-11-03 "tp1근처면 익절 평단 근처면 본절") — 서버 `outcome` 그대로. */
export interface OutcomeWord {
  code: SaleOutcome;
  /** 익절 · 본절 · 손절. */
  word: string;
  /** 한국 관례 — 익절 빨강 · 본절 무채색 · 손절 파랑. */
  tone: 'up' | 'down' | null;
  /** 근거 값(툴팁) — 실현 손익률 · 그 시장 본절 폭. */
  tip: string | null;
}

/**
 * 매도 체결의 결과 말 — 서버가 실현손익(수수료 · 세금 뺀 값)을 판 주식의 원가에 대어 ±본절 폭 위 · 안 · 아래로 정한 코드를 옮길 뿐,
 * 화면이 판정하지 않는다. 매수 · 결과가 없는 매도(실현손익을 모름 — 원장 미반영 · 체결 행 없음)는 null: 손절로 메우지 않고 주문
 * 목적(기제)만 보인다.
 */
export function outcomeOf(f: Pick<FillRow, 'side' | 'outcome' | 'outcome_band_pct' | 'realized_pct'>): OutcomeWord | null {
  if (f.side !== 'SELL' || f.outcome === null) return null;
  const tone = f.outcome === 'TAKE_PROFIT' ? 'up' : f.outcome === 'STOP_LOSS' ? 'down' : null;
  const parts = [f.realized_pct !== null ? `실현 ${pctText(f.realized_pct, 2)}` : null, f.outcome_band_pct !== null ? `본절 폭 ±${f.outcome_band_pct}%` : null].filter(Boolean);
  return { code: f.outcome, word: say('saleOutcome', f.outcome), tone, tip: parts.length ? `${parts.join(' · ')} (수수료 · 세금 뺀 실현손익 ÷ 판 주식 원가)` : null };
}

/** 10진 문자열 → (정수, 자릿수). 형식이 다르면 null. */
function exact(value: string): { n: bigint; scale: number } | null {
  const m = /^(-?)(\d+)(?:\.(\d+))?$/.exec(value);
  if (!m) return null;
  const [, sign, whole, fraction = ''] = m;
  const n = BigInt(`${whole}${fraction}`);
  return { n: sign ? -n : n, scale: fraction.length };
}

/** 10진 문자열의 정확한 합(자릿수는 가장 긴 쪽) — 하나라도 형식이 다르면 null. */
export function decimalSum(values: readonly string[]): string | null {
  const parts = values.map(exact);
  if (parts.some((p) => p === null)) return null;
  const scale = Math.max(0, ...parts.map((p) => p!.scale));
  const total = parts.reduce((s, p) => s + p!.n * 10n ** BigInt(scale - p!.scale), 0n);
  const neg = total < 0n;
  const digits = (neg ? -total : total).toString().padStart(scale + 1, '0');
  const body = scale === 0 ? digits : `${digits.slice(0, -scale)}.${digits.slice(-scale)}`;
  return `${neg ? '-' : ''}${body}`;
}

/**
 * 이어지는 매도 묶음의 줄 — 한 건이면 그 건의 줄, 여러 건이면 Σ 금액 · Σ/Σ 손익률. 매수 묶음 · 칸이 없는 묶음은 null.
 * 한 건이라도 값이 없으면 그 건의 사유(묶음 값을 지어내지 않는다).
 */
export function groupPnl(items: readonly PnlCells[], currency: string | null): PnlLine | null {
  const lines = items.map((f) => fillPnl(f, currency));
  if (lines.length === 0 || lines.some((l) => l === null)) return null;
  if (items.length === 1) return lines[0];
  const blank = lines.find((l) => l!.text === null);
  if (blank) return blank;
  const amount = decimalSum(items.map((f) => f.realized!));
  if (amount === null) return null;
  const basis = items.every((f) => f.realized_basis !== null) ? decimalSum(items.map((f) => f.realized_basis!)) : null;
  const pct = basis !== null && Number(basis) > 0 ? pctText((Number(amount) / Number(basis)) * 100, 1) : null;
  return { text: [pnlAmount(amount, currency), pct].filter(Boolean).join(' · '), tone: toneOf(amount), why: null, tip: null };
}

/**
 * 정정이 체결가를 바꿨는지 — 표 · 목록의 "정정됨" 배지는 이때만(O-29 11-04 정민님: 체결 100건 중 90건이 수수료만 정정돼 배지가 거의 모든
 * 줄에 붙었다). 수수료만 바뀐 정정은 상세(시트 · 툴팁)에만 보인다. `current` = 지금 행의 체결가(정정 뒤 원장 값), `r.price` = 기록 원본.
 * 수량은 정정 대상이 아니다(서버 `fill_pnl` 은 체결가 · 수수료만 고친다).
 */
export function priceRestated(current: string, r: FillRestated | null): boolean {
  return r !== null && Number(r.price) !== Number(current);
}

/** 정정된 체결의 시트 한 줄 값 — "기록 원본 100,000.00 · 수수료 72,593.34 (증권사 기록으로 체결가 · 수수료 정정)". 근거 원문 · 시각은 툴팁. */
export function restatedLine(r: FillRestated, price: (v: string) => string, fee: (v: string) => string, stamp: (iso: string) => string): { value: string; hint: string } {
  return {
    value: `기록 원본 ${price(r.price)} · 수수료 ${fee(r.fee)} (${r.reason})`,
    hint: [r.applied_at ? `정정 ${stamp(r.applied_at)}` : null, r.source].filter(Boolean).join('\n'),
  };
}
