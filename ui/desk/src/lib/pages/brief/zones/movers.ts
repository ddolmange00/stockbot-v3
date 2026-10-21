/**
 * Q 장중 급변 · 상위 — 스윕 종목 행(`ui.atlas_intraday.v1` stocks)의 현재가 칸(순수).
 * `price` = 정수, `price_scale` = 소수 자릿수(서버 sweep: 국장 0 = 원 단위, 미장 4 = 소수 넷째 자리) — 표시 값 = price ÷ 10^scale.
 * (2026-10-21 이전에는 price ÷ scale 로 나눠 국장이 0 으로 나뉘어 ∞, 미장은 2,500 배로 보였다.)
 * 값이 없으면 0 이나 '—' 로 덮지 않고 왜 없는지를 짧은 글자 + 툴팁 사유로 낸다.
 */
import type { IntradayStock } from '../../../data/atlasIntraday';

export interface PriceCell {
  text: string;
  /** 값이 없거나 읽을 수 없을 때의 사유(툴팁) — 값이 있으면 null. */
  reason: string | null;
}

export function moverPrice(row: Pick<IntradayStock, 'price'> | undefined, scale: number, market: 'KR' | 'US'): PriceCell {
  if (row === undefined) return { text: '시세 없음', reason: '이번 장중 스윕에 이 종목 시세 행이 없음' };
  if (row.price === null) return { text: '미수신', reason: '이번 장중 스윕에서 현재가를 받지 못함(KIS 응답 현재가 0 또는 빈 값)' };
  if (!Number.isInteger(scale) || scale < 0) return { text: '단위 오류', reason: `현재가 소수 자릿수가 잘못됨(${scale})` };
  const v = row.price / 10 ** scale;
  if (!Number.isFinite(v)) return { text: '단위 오류', reason: `현재가를 읽을 수 없음(${row.price}, 소수 ${scale}자리)` };
  const digits = market === 'KR' ? 0 : 2;
  return { text: v.toLocaleString('ko-KR', { minimumFractionDigits: digits, maximumFractionDigits: digits }), reason: null };
}
