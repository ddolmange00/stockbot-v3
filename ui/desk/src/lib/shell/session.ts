/**
 * 세션 표시 — ui.market_session.v1(러너가 부팅한 거래소 달력으로 서버가 요청 때 계산한 시장별 상태)만 쓴다. 상단 바 세션 칩(T4)과
 * 브리핑 머리줄이 같이 쓴다. 시계·시간표로 세션을 추정하지 않는다 — 시장 줄이 `NOT_READY` 면 "미상" + 서버 사유 그대로.
 * 시각은 KST 로 적는다(서버 값은 RFC3339 UTC). 휴장일의 `CLOSED` 는 서버 `day` 가 거래일이 아니라고 할 때만 "휴장"이라 적는다.
 */
import { sessionRow, type MarketSessionData, type MarketSessionMarket, type MarketSessionRow } from '../data/marketSession';
import { reasonText } from '../blank';
import { kstHm, sessionLabel } from '../format';

export interface SessionView {
  /** 국장·미장 이름표. 그 시장을 모르면 null(둘 다 null 이면 칩은 "세션 미상"). */
  kr: string | null;
  us: string | null;
  /** 풀이(툴팁) — 시장마다 상태 · 휴장 사유 · 특별 장시간 · 다음 전환(KST) · 사유. */
  text: string;
}

const NAME: Record<MarketSessionMarket, string> = { KR: '국장', US: '미장' };

/** 칩 이름표 — 서버 상태 원문의 짧은 이름, 거래일이 아닌 날의 CLOSED 는 "휴장". 모르면 null. */
export function sessionChipLabel(row: MarketSessionRow | null): string | null {
  if (row === null || row.status !== 'READY' || row.state === null) return null;
  if (row.state === 'CLOSED' && row.day !== null && row.day !== 'TRADING_DAY') return '휴장';
  return sessionLabel(row.market, row.state);
}

/** 시장 한 줄 풀이. */
export function sessionLine(market: MarketSessionMarket, row: MarketSessionRow | null, nowMs: number): string {
  const name = NAME[market];
  if (row === null) return `${name} 세션 판정 불가 — 응답에 ${market} 줄 없음`;
  if (row.status !== 'READY' || row.state === null) return `${name} 세션 판정 불가 — ${reasonText(row.blank_reason, row.status === 'READY' ? null : row.status)}`;
  const parts = [`${name} ${sessionLabel(market, row.state, false)}`];
  if (row.day_reason) parts.push(row.day_reason);
  if (row.special) parts.push(row.special.note);
  if (row.next) {
    parts.push(`다음 ${sessionLabel(market, row.next.state, false)} ${kstHm(row.next.at, nowMs)} KST`);
    if (row.blank_reason) parts.push(row.blank_reason);
  } else {
    parts.push(`다음 전환 값 없음 — ${reasonText(row.blank_reason)}`);
  }
  return parts.join(' · ');
}

export function sessionView(d: MarketSessionData, nowMs: number): SessionView {
  const kr = sessionRow(d, 'KR');
  const us = sessionRow(d, 'US');
  const krLabel = sessionChipLabel(kr);
  const usLabel = sessionChipLabel(us);
  if (krLabel === null && usLabel === null) {
    return { kr: null, us: null, text: `세션 판정 불가 — ${reasonText(d.blank_reason ?? kr?.blank_reason ?? us?.blank_reason)}` };
  }
  return {
    kr: krLabel ?? '판정 불가',
    us: usLabel ?? '판정 불가',
    text: `${sessionLine('KR', kr, nowMs)} / ${sessionLine('US', us, nowMs)} — 거래소 달력 기준`,
  };
}
