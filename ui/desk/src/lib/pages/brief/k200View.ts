/**
 * K200 옵션 그림의 배치(FIX-1021 B7 — 정민님 "옵션은 왜 그냥 표만 띡 나오냐"). 값은 전부 서버(`surface_http/options_chain.rs`) — 여기서는
 * 막대 높이(최댓값 대비 비율)와 선의 자리(축 안 0–1)만 정한다. 빈 값은 0 막대 · 0 점으로 그리지 않고 비워 둔다(사유는 서버 문장).
 */
import type { FrontOi, OptionChain, OptionExpiry } from '../../data/macroPanel';

export interface OiBar {
  strike: number;
  atm: boolean;
  /** 서버 미결제약정(계약) — 없으면 null. */
  call: number | null;
  put: number | null;
  /** 최댓값 대비 높이 0–1(값이 없으면 null — 막대 없음). */
  callH: number | null;
  putH: number | null;
  callWhy: string | null;
  putWhy: string | null;
}

export interface OiBars {
  expiry: string;
  bars: OiBar[];
  /** 두 옆을 통틀은 최대 미결제(축 눈금). 값이 하나도 없으면 null. */
  max: number | null;
  /** 행사가 이름표 간격(막대 n 개 중 몇 개마다) — 등가격은 늘 이름표. */
  labelEvery: number;
  /** 기초자산(코스피 200) 종가의 가로 자리 0–1(막대 열 가운데 기준) — 체인 범위 밖이거나 종가가 없으면 null. */
  underlyingX: number | null;
  /** 그림 범위 밖으로 둔 행사가 — 수와 미결제 몫(콜 + 풋, 값 있는 것 기준 0–1). 다 그렸으면 count 0 · share null. */
  outside: { count: number; share: number | null };
}

/**
 * 막대 그림 범위 — 기초자산(없으면 등가격) ±20 % 와, 그 월물의 콜 · 풋 최대 미결제 행사가를 덮는 행사가만 그린다(리드 11-01, 정민님 위임:
 * 근월물 346 행사가 732.5–1,595 를 다 그리면 먼 외가격 몇 개가 축을 넓혀 등가격 근처가 바코드처럼 눌렸다). 밖으로 둔 것은 제목에 수와
 * 미결제 몫으로 적는다(숨기지 않음).
 */
export const OI_WINDOW = 0.2;

/**
 * 근월물 전 행사가 미결제 막대(서버 `front_oi` — 콜 위 · 풋 아래, 행사가 오름차순). `atm` = 그 월물의 등가격 행사가(서버 `expiries[].atm_strike`).
 * 행이 없으면 null(호출자가 사유를 보인다).
 */
export function oiBars(front: FrontOi | null, atm: number | null = null, underlying: number | null = null): OiBars | null {
  if (!front || front.rows.length === 0) return null;
  const all = [...front.rows].sort((a, b) => a.strike - b.strike);
  const base = underlying ?? atm;
  let rows = all;
  if (base !== null && base > 0) {
    const top = (pick: (r: (typeof all)[number]) => number | null) =>
      all.reduce<(typeof all)[number] | null>((best, r) => ((pick(r) ?? -1) > (best === null ? -1 : (pick(best) ?? -1)) ? r : best), null);
    const callTop = top((r) => r.call_oi);
    const putTop = top((r) => r.put_oi);
    const from = Math.min(base * (1 - OI_WINDOW), putTop?.strike ?? Infinity);
    const to = Math.max(base * (1 + OI_WINDOW), callTop?.strike ?? -Infinity);
    const inside = all.filter((r) => r.strike >= from && r.strike <= to);
    if (inside.length >= 2) rows = inside;
  }
  const oiOf = (rs: readonly (typeof all)[number][]) => rs.reduce((s, r) => s + (r.call_oi ?? 0) + (r.put_oi ?? 0), 0);
  const allOi = oiOf(all);
  const outsideCount = all.length - rows.length;
  const outside = { count: outsideCount, share: outsideCount > 0 && allOi > 0 ? (allOi - oiOf(rows)) / allOi : null };
  const vals = rows.flatMap((r) => [r.call_oi, r.put_oi]).filter((v): v is number => v !== null);
  const max = vals.length ? Math.max(...vals) : null;
  const h = (v: number | null) => (v === null || max === null || max <= 0 ? null : v / max);
  const lo = rows[0].strike;
  const hi = rows[rows.length - 1].strike;
  const n = rows.length;
  const underlyingX = underlying !== null && n > 1 && underlying >= lo && underlying <= hi ? (0.5 + ((underlying - lo) / (hi - lo)) * (n - 1)) / n : null;
  return {
    expiry: front.expiry,
    max,
    labelEvery: Math.max(1, Math.ceil(n / 12)),
    underlyingX,
    outside,
    bars: rows.map((r) => ({
      strike: r.strike,
      atm: atm !== null && r.strike === atm,
      call: r.call_oi,
      put: r.put_oi,
      callH: h(r.call_oi),
      putH: h(r.put_oi),
      callWhy: r.call_oi === null ? r.call_oi_blank_reason : null,
      putWhy: r.put_oi === null ? r.put_oi_blank_reason : null,
    })),
  };
}

export interface TermPoint {
  expiry: string;
  /** 0–1 가로 자리(월물 순서, 양 끝 6 % 안쪽). */
  x: number;
  call: number | null;
  put: number | null;
  /** 0–1 세로 자리(위 = 큰 값). 값이 없으면 null. */
  callY: number | null;
  putY: number | null;
}

export interface IvTerm {
  points: TermPoint[];
  lo: number;
  hi: number;
  /** 0–100 × 0–100 상자의 선(값이 빈 월물에서 끊긴다). */
  callPath: string;
  putPath: string;
}

/** 등가격 IV 기간구조 — 월물 순서대로 콜 · 풋 IV(서버 값). 값이 둘 미만이면 null(선이 안 된다). */
export function ivTerm(expiries: readonly OptionExpiry[]): IvTerm | null {
  const vals = expiries.flatMap((e) => [e.call_iv, e.put_iv]).filter((v): v is number => v !== null);
  if (vals.length < 2) return null;
  let lo = Math.min(...vals);
  let hi = Math.max(...vals);
  if (hi - lo < 1e-9) {
    lo -= 1;
    hi += 1;
  }
  const n = expiries.length;
  const y = (v: number | null) => (v === null ? null : (v - lo) / (hi - lo));
  const points = expiries.map((e, i) => ({
    expiry: e.expiry,
    // 양 끝 6 % 안쪽 — 끝 월물의 점 · 이름표가 그림 밖으로 나가지 않게.
    x: n === 1 ? 0.5 : 0.06 + (0.88 * i) / (n - 1),
    call: e.call_iv,
    put: e.put_iv,
    callY: y(e.call_iv),
    putY: y(e.put_iv),
  }));
  const path = (key: 'callY' | 'putY') => {
    let d = '';
    let pen = false;
    for (const p of points) {
      const v = p[key];
      if (v === null) {
        pen = false;
        continue;
      }
      d += `${pen ? 'L' : 'M'}${(p.x * 100).toFixed(2)} ${(100 - v * 100).toFixed(2)}`;
      pen = true;
    }
    return d;
  };
  return { points, lo, hi, callPath: path('callY'), putPath: path('putY') };
}

/** 등가격 IV 칸이 빈 월물 — 콜 · 풋 사유가 같으면 한 문장으로(서버 문장 그대로). */
export function ivBlank(e: OptionExpiry): { both: string | null; call: string | null; put: string | null } {
  const call = e.call_iv === null ? (e.call_iv_blank_reason ?? '값 없음') : null;
  const put = e.put_iv === null ? (e.put_iv_blank_reason ?? '값 없음') : null;
  if (call !== null && put !== null && call === put) return { both: call, call: null, put: null };
  return { both: null, call, put };
}

export interface IvSmile {
  expiry: string;
  lo: number;
  hi: number;
  /** 0–100 × 0–100 상자의 선(값이 빈 행사가에서 끊긴다). */
  callPath: string;
  putPath: string;
  /** 첫 · 끝 행사가(가로 축 이름표). */
  first: number;
  last: number;
  /** 기초자산 종가의 가로 자리 0–1 — 범위 밖이면 null. */
  underlyingX: number | null;
}

/** 근월 IV 스마일 — 행사가별 콜 · 풋 IV(서버 값, 0 · 빈 값은 잇지 않음). 값이 둘 미만이면 null. */
export function ivSmile(chain: OptionChain | null, underlying: number | null = null): IvSmile | null {
  if (!chain || chain.rows.length < 2) return null;
  const rows = [...chain.rows].sort((a, b) => a.strike - b.strike);
  const vals = rows.flatMap((r) => [r.call.iv, r.put.iv]).filter((v): v is number => v !== null);
  if (vals.length < 2) return null;
  let lo = Math.min(...vals);
  let hi = Math.max(...vals);
  if (hi - lo < 1e-9) {
    lo -= 1;
    hi += 1;
  }
  const first = rows[0].strike;
  const last = rows[rows.length - 1].strike;
  const x = (s: number) => (last === first ? 50 : ((s - first) / (last - first)) * 100);
  const path = (side: 'call' | 'put') => {
    let d = '';
    let pen = false;
    for (const r of rows) {
      const v = r[side].iv;
      if (v === null) {
        pen = false;
        continue;
      }
      d += `${pen ? 'L' : 'M'}${x(r.strike).toFixed(2)} ${(100 - ((v - lo) / (hi - lo)) * 100).toFixed(2)}`;
      pen = true;
    }
    return d;
  };
  const underlyingX = underlying !== null && underlying >= first && underlying <= last && last > first ? (underlying - first) / (last - first) : null;
  return { expiry: chain.expiry, lo, hi, callPath: path('call'), putPath: path('put'), first, last, underlyingX };
}
