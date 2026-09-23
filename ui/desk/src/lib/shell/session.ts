/**
 * 세션 표시 — ui.safety.v1 `market_session`(워커 quote_poll 의 세션 phase 원문)만 쓴다. 상단 바 세션 칩(T4)과
 * 브리핑 머리줄이 같이 쓴다. STALE 이거나 값이 없으면 "세션 미상" + 사유. 시간표로 세션을 추정하지 않는다.
 */
import type { SafetyData } from '../data/contracts';
import { kstStamp, sessionLabel } from '../format';

export interface SessionView {
  /** 국장·미장 이름표. 세션을 모르면 둘 다 null. */
  kr: string | null;
  us: string | null;
  /** 원문 풀이(툴팁) — phase 원문·상태·기준 시각·사유. */
  text: string;
}

export function sessionView(d: SafetyData, nowMs: number): SessionView {
  const s = d.market_session;
  if (s === null) {
    return { kr: null, us: null, text: `세션 미상 — ${d.blank_reason ?? '사유 미제공(market_session null)'}` };
  }
  const stamp = s.as_of ? ` · 기준 ${kstStamp(s.as_of, nowMs)}` : '';
  if (s.status === 'STALE' || (s.kr_phase === null && s.us_phase === null)) {
    return { kr: null, us: null, text: `세션 미상 — ${s.blank_reason ?? '사유 미제공'}${s.status ? ` · ${s.status}` : ''}${stamp}` };
  }
  return {
    kr: s.kr_phase === null ? '—' : sessionLabel('KR', s.kr_phase),
    us: s.us_phase === null ? '—' : sessionLabel('US', s.us_phase),
    text: `백엔드 세션 · 국장 ${s.kr_phase ?? '미상'} · 미장 ${s.us_phase ?? '미상'}${s.status ? ` · ${s.status}` : ''}${stamp}${s.blank_reason ? ` · ${s.blank_reason}` : ''}`,
  };
}
