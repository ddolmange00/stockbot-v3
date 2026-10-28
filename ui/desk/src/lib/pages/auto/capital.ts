/**
 * 자금 한 줄(정민님 2026-10-28 "전체 총 평가금액, 보유주식들 평가금액 … 지금 들어가있는 금액이 총 얼마이고 추매위해 남겨둔 금액은 얼마고 여유
 * 금액은 얼마인지") — 서버 `capital`(계좌 · 포트폴리오 모델)의 칸을 화면 글자로만 바꾼다. 더하거나 나누지 않는다:
 * 보유 평가금액 · 투입 금액(매입) · 추매 예약 · 걸린 매수 주문(건수) · 신규 진입 가능, 추매 부족은 서버 값이 0 보다 클 때만. 총평가금액은
 * 바로 위 큰 숫자(같은 값을 두 번 보이지 않는다). 값이 없는 칸은 숫자 0 이 아니라 서버 사유의 머리말.
 */
import { headClause, reasonText } from '../../blank';
import type { Capital, CapitalFigure } from '../../data/runtime';
import type { AccountPnl } from '../../data/accountPnl';
import { decimalText } from './view';

export interface CapCell {
  label: string;
  /** 단위 없는 금액 글자 — 값이 없으면 null(그 칸은 `why`). */
  value: string | null;
  unit: string;
  /** 값이 없을 때의 사유 머리말. */
  why: string | null;
  /** 금액 옆 작은 글자(걸린 매수 주문 건수). */
  extra: string | null;
}

/** 금액 글자(단위 없이) — 원화는 원 단위, 그 밖은 소수 둘째 자리. 값은 서버 그대로. */
export function capNum(v: string, currency: string): string {
  const n = Number(v);
  if (!Number.isFinite(n)) return decimalText(v);
  const krw = currency === 'KRW';
  const body = Math.abs(n).toLocaleString('ko-KR', { minimumFractionDigits: krw ? 0 : 2, maximumFractionDigits: krw ? 0 : 2 });
  return `${n < 0 ? '−' : ''}${body}`;
}

export const capUnit = (currency: string): string => (currency === 'KRW' ? '원' : currency);

/**
 * `cap` 의 칸들. `short` = 폰(칸 이름을 짧게). 보유 평가금액 = 같은 응답의 계좌 손익 묶음 `pnl.unrealized.market_value`(보유수량 × 기준가의
 * 합 = 보유 표 평가금액 열의 합 · 평가손익과 같은 기준가, 10-28) — 묶음이 없으면 빈칸 + `pnlWhy`.
 */
export function capCells(cap: Capital, short: boolean, pnl: AccountPnl | null, pnlWhy: string | null = null): CapCell[] {
  const held: CapitalFigure = pnl
    ? { amount: pnl.unrealized.market_value, as_of: pnl.unrealized.as_of, source: pnl.unrealized.source, blank_reason: pnl.unrealized.market_value === null ? (pnl.unrealized.blank_reason ?? '보유 평가 없음') : null }
    : { amount: null, as_of: null, source: 'BROKER_HOLDINGS_AT_MARK', blank_reason: pnlWhy ?? '계좌 손익 묶음 없음' };
  const cell = (label: string, f: CapitalFigure, extra: string | null = null): CapCell => ({
    label,
    value: f.amount !== null ? capNum(f.amount, cap.currency) : null,
    unit: capUnit(cap.currency),
    why: f.amount === null ? headClause(reasonText(f.blank_reason)).head : null,
    extra: f.amount !== null ? extra : null,
  });
  const out = [
    cell(short ? '보유 평가' : '보유 평가금액', held),
    cell('투입 금액(매입)', cap.invested),
    cell('추매 예약', cap.addbuy_reserved),
    cell(short ? '걸린 매수' : '걸린 매수 주문', cap.working_buys, cap.working_buys.count !== null ? `${cap.working_buys.count}건` : null),
    cell('신규 진입 가능', cap.free_cash),
  ];
  const lack = cap.addbuy_unfunded.amount;
  if (lack !== null && Number(lack) > 0) out.push(cell('추매 부족', cap.addbuy_unfunded));
  return out;
}

/**
 * 러너가 증권사 현금을 못 쓰고 판단했을 때(장 마감 뒤 조회 만료 등, 서버 `plan_cash_basis = LEDGER`) 계획 칸들이 어떤 값인지 한 줄 —
 * 마지막 증권사 조회 값에서 이어진 장부 현금 기준. 아니면 null.
 */
export function capCarried(cap: Capital): string | null {
  return cap.plan_cash_basis === 'LEDGER' ? '추매 예약 · 신규 진입 가능 — 마지막 조회 기준' : null;
}
