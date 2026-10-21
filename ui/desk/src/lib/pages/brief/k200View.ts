/**
 * K200 옵션 그림의 배치(FIX-1021 B7 — 정민님 "옵션은 왜 그냥 표만 띡 나오냐"). 값은 전부 서버(`surface_http/options_chain.rs`) — 여기서는
 * 막대 높이(최댓값 대비 비율)와 선의 자리(축 안 0–1)만 정한다. 빈 값은 0 막대 · 0 점으로 그리지 않고 비워 둔다(사유는 서버 문장).
 */
import type { OptionChain, OptionExpiry } from '../../data/macroPanel';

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
}

/** 근월 체인의 행사가별 미결제 막대(콜 위 · 풋 아래). 체인 행이 없으면 null(호출자가 서버 사유를 보인다). */
export function oiBars(chain: OptionChain | null): OiBars | null {
  if (!chain || chain.rows.length === 0) return null;
  const vals = chain.rows.flatMap((r) => [r.call.open_interest, r.put.open_interest]).filter((v): v is number => v !== null);
  const max = vals.length ? Math.max(...vals) : null;
  const h = (v: number | null) => (v === null || max === null || max <= 0 ? null : v / max);
  return {
    expiry: chain.expiry,
    max,
    labelEvery: Math.max(1, Math.ceil(chain.rows.length / 12)),
    bars: chain.rows.map((r) => ({
      strike: r.strike,
      atm: r.atm,
      call: r.call.open_interest,
      put: r.put.open_interest,
      callH: h(r.call.open_interest),
      putH: h(r.put.open_interest),
      callWhy: r.call.open_interest === null ? r.call.open_interest_blank_reason : null,
      putWhy: r.put.open_interest === null ? r.put.open_interest_blank_reason : null,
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
