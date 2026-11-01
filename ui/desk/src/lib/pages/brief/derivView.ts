/**
 * 브리핑 › 파생(DESK-1101 §5-3, 시안 A) 맨 위 숫자 여섯 · 해석 줄 — 서버 값을 화면 말로 옮기기만 한다(새 판정 · 계산 없음).
 * 원천: K200 옵션 = `ui.macro_panel.v1` `k200_options`(KRX 일별 — 최종거래일 · 만기까지 거래일도 서버), 야간선물 · VKOSPI · 옵션 해석 =
 * `ui.market_direction.v1`(`night` · `markets[KR].evidence` · `options_read`). 값이 없으면 null + 서버 사유(없으면 어느 답에 무엇이 없는지).
 */
import { expiryText, type K200Options, type MacroCell } from '../../data/macroPanel';
import { directionOf, NIGHT_FUTURE_KEY, type LeanCode, type MarketDirectionData } from '../../data/marketDirection';
import { say } from '../../glossary';
import { dayLabel } from './view';

/** 매크로 패널 칸 중 파생이 정본인 칸(VKOSPI · K200 풋/콜 거래량, §5-10) — 매크로 화면은 그리지 않는다. */
export const DERIV_CELLS: readonly string[] = ['kr_mkt_vkospi', 'kr_opt_k200_put_call'];

export type DerivFactId = 'k200' | 'night' | 'vkospi' | 'putCall' | 'expiry' | 'maxOi';

export interface DerivFact {
  id: DerivFactId;
  label: string;
  /** 큰 글자(이미 화면 말) — 없으면 null, 까닭은 `why`. */
  value: string | null;
  why: string | null;
  /** 아래 작은 한 줄. */
  sub: string | null;
  tone: 'up' | 'down' | null;
  /** 값의 출처 · 근거(툴팁). */
  tip: string | null;
  /** 낡은 값이면 그 사유(값은 흐리게 그대로). */
  stale: string | null;
}

const n2 = (v: number) => v.toLocaleString('ko-KR', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
const strike = (v: number) => v.toLocaleString('ko-KR', { minimumFractionDigits: 1, maximumFractionDigits: 1 });
const count = (v: number) => v.toLocaleString('ko-KR');
const signedPct = (v: number) => `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(2)}%`;
const toneOf = (v: number | null): 'up' | 'down' | null => (v === null || v === 0 ? null : v > 0 ? 'up' : 'down');

/** 답을 아직 받지 않았을 때의 까닭(어느 답인지). */
const NOT_YET_OPTIONS = 'K200 옵션 답(매크로 패널)을 아직 받지 않음';
const NOT_YET_DIRECTION = '시장 방향 답을 아직 받지 않음';

/**
 * 맨 위 숫자 여섯 — K200 · 야간선물 · VKOSPI · 풋/콜 미결제(전 월물) · 근월물 만기까지 · 근월 최대 미결제 행사가.
 * `vkCell` = 매크로 패널의 VKOSPI 칸(낡음 판정 규칙을 그 칸의 서버 규칙 이름으로 말하려고 — 없으면 시장 방향 근거의 표지만).
 */
export function derivFacts(k: K200Options | null, md: MarketDirectionData | null, vkCell: MacroCell | null = null): DerivFact[] {
  const front = k?.expiries[0] ?? null;
  const night = md?.night.find((r) => r.key === NIGHT_FUTURE_KEY) ?? null;
  const vk = md ? (directionOf(md, 'KR')?.evidence.find((e) => e.key === 'KR_VKOSPI') ?? null) : null;
  const read = md?.options_read ?? null;
  const optionsStale = k?.stale ? `${k.session ?? '기준일 없음'} 값 — ${say('macroStaleRule', k.stale_rule, k.stale_rule ?? '판정 규칙 없음')}` : null;
  const pcVolume = k?.put_call_volume?.value ?? null;

  const k200: DerivFact = {
    id: 'k200',
    label: '코스피 200',
    value: k?.underlying != null ? n2(k.underlying) : null,
    why: k ? (k.underlying_blank_reason ?? k.session_blank_reason ?? '코스피 200 종가 없음') : NOT_YET_OPTIONS,
    sub: k?.session ? `${dayLabel(k.session)} 종가` : null,
    tone: null,
    tip: k ? `${k.attribution} · 옵션 등가격의 기준 종가` : null,
    stale: optionsStale,
  };

  const nightFact: DerivFact = {
    id: 'night',
    label: 'K200 야간선물',
    value: night ? signedPct(night.change_pct) : null,
    why: md ? '야간 움직임 답에 K200 야간선물 행이 없음' : NOT_YET_DIRECTION,
    sub: night ? [night.price !== null ? n2(night.price) : null, night.size].filter((x): x is string => !!x).join(' · ') || null : null,
    tone: night ? toneOf(night.change_pct) : null,
    tip: night ? [night.read ?? night.read_blank_reason, night.basis].filter((x): x is string => !!x).join(' · ') : null,
    stale: null,
  };

  const vkospi: DerivFact = {
    id: 'vkospi',
    label: 'VKOSPI',
    value: vk?.value != null ? n2(vk.value) : null,
    why: md ? (vk ? (vk.value_blank_reason ?? 'VKOSPI 값 없음') : '시장 방향 답의 국장 근거에 VKOSPI 가 없음') : NOT_YET_DIRECTION,
    sub: vk ? (vk.meaning ?? vk.meaning_blank_reason) : null,
    tone: null,
    tip: vk ? `${vk.source}${vk.as_of ? ` · 기준 ${vk.as_of}` : ''}${vk.window_points ? ` · ${vk.window_points}거래일 중 위치` : ''}` : null,
    // 낡음 = 서버 표지(시장 방향 근거 `stale`), 판정 규칙 이름은 같은 값의 매크로 칸이 싣는 서버 규칙(MacroPanel 과 같은 말).
    stale: vk?.stale
      ? `${vk.as_of ?? '기준일 없음'} 값 — ${vkCell?.stale_rule ? say('macroStaleRule', vkCell.stale_rule, vkCell.stale_rule) : '시장 방향 근거가 낡음으로 표시'}`
      : null,
  };

  const pc = k?.put_call_oi ?? null;
  const putCall: DerivFact = {
    id: 'putCall',
    label: '풋/콜 미결제 · 전 월물',
    value: pc?.value != null ? n2(pc.value) : null,
    why: k ? (pc?.value_blank_reason ?? k.put_call_oi_blank_reason ?? '풋/콜 미결제 비율 없음') : NOT_YET_OPTIONS,
    sub: [read?.put_call_oi_rank_word ?? null, pcVolume !== null ? `거래량 ${n2(pcVolume)}` : null, pc?.thin_sample ? '표본 적음' : null]
      .filter((x): x is string => !!x)
      .join(' · ') || null,
    tone: null,
    tip: pc && pc.value !== null ? `풋 미결제 ${count(pc.put)} ÷ 콜 미결제 ${count(pc.call)}계약 · 전 월물 합` : null,
    stale: optionsStale,
  };

  const expiry: DerivFact = {
    id: 'expiry',
    label: front ? `${expiryText(front.expiry)} 만기까지` : '근월물 만기까지',
    value: front?.sessions_to_expiry == null ? null : front.sessions_to_expiry === 0 ? '오늘 만기 마감' : `거래일 ${front.sessions_to_expiry}`,
    why: k ? (front ? (front.sessions_to_expiry_blank_reason ?? '만기까지 거래일 없음') : '월물 행이 없음') : NOT_YET_OPTIONS,
    sub: front?.expiry_date ? `${dayLabel(front.expiry_date)} 최종거래일` : (front?.expiry_date_blank_reason ?? null),
    tone: null,
    tip: front?.expiry_date ? '최종거래일 = 그 달 둘째 목요일(휴장이면 앞 개장일) · 거래일 = 오늘 다음 개장일부터 그날까지' : null,
    stale: null,
  };

  const call = front?.max_oi_call ?? null;
  const put = front?.max_oi_put ?? null;
  const maxOi: DerivFact = {
    id: 'maxOi',
    label: '콜 최대 미결제',
    value: call?.strike != null ? strike(call.strike) : null,
    why: k ? (call?.strike_blank_reason ?? (front ? '최대 미결제 행사가 없음' : '월물 행이 없음')) : NOT_YET_OPTIONS,
    sub: put ? (put.strike !== null ? `풋 최대 ${strike(put.strike)}` : (put.strike_blank_reason ?? null)) : null,
    tone: null,
    tip:
      front && (call?.open_interest != null || put?.open_interest != null)
        ? `${expiryText(front.expiry)} · 콜 ${call?.open_interest != null ? `${count(call.open_interest)}계약` : '—'} · 풋 ${put?.open_interest != null ? `${count(put.open_interest)}계약` : '—'}`
        : null,
    stale: optionsStale,
  };

  return [k200, nightFact, vkospi, putCall, expiry, maxOi];
}

export interface DerivReading {
  /** 맨 앞 한 문장(시장 방향 `options_read` — 변동성 · 풋/콜 순위 · 하락 대비). 없으면 null. */
  lead: { lean: LeanCode | null; word: string | null; text: string } | null;
  /** 옵션 해석 줄(`k200_options.reading.lines` — 문장 있는 줄만, 서버 순서). */
  lines: string[];
}

/** 해석 — 서버 문장만(화면이 짓지 않는다). 문장 없는 줄은 빼고, 아무것도 없으면 lead null · lines []. */
export function derivReading(k: K200Options | null, md: MarketDirectionData | null): DerivReading {
  const r = md?.options_read ?? null;
  return {
    lead: r?.sentence ? { lean: r.lean, word: r.lean_word, text: r.sentence } : null,
    lines: (k?.reading?.lines ?? []).map((l) => l.text).filter((t): t is string => !!t),
  };
}
