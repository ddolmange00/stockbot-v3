/**
 * 캔버스 차트의 배치 계산(순수 함수) — 서버 봉(10진 문자열)을 그리기 좌표로 옮길 뿐이다. 값·지표·판정은 만들지 않는다:
 * 이동평균·패턴·지지/저항을 화면이 계산하지 않고, 겹치는 선은 서버가 준 레벨(러너 시나리오 진입·손절·목표 · 포지션 평단·손절)뿐이다.
 */
import type { Bar, BreakMark, ChartCut, PriceBasis } from '../../data/instrument';

/** 그리기용 봉(수는 좌표 계산에만 — 글자는 서버 문자열 그대로). */
export interface PlotBar {
  bar: Bar;
  o: number;
  h: number;
  l: number;
  c: number;
  v: number | null;
}

export function plotBars(bars: readonly Bar[]): PlotBar[] {
  return bars.map((bar) => ({ bar, o: Number(bar.open), h: Number(bar.high), l: Number(bar.low), c: Number(bar.close), v: bar.volume }));
}

/** 서버 문자열의 소수 자릿수(축 글자를 서버와 같은 자릿수로 쓰려고). */
export function decimals(bars: readonly Bar[]): number {
  let most = 0;
  for (const b of bars) {
    for (const s of [b.open, b.high, b.low, b.close]) {
      const dot = s.indexOf('.');
      if (dot >= 0) most = Math.max(most, s.length - dot - 1);
    }
  }
  return Math.min(most, 4);
}

/** 보이는 구간 [from, to) — 길이 `span`(최소 `min`)을 `end` 에서 끝나게, 전체 안으로 자른다. span·end 는 소수여도 된다(정수 봉으로 반올림). */
export function clampWindow(total: number, end: number, span: number, min = 10): { from: number; to: number } {
  if (total <= 0) return { from: 0, to: 0 };
  const width = Math.round(Math.max(Math.min(span, total), Math.min(min, total)));
  const to = Math.min(Math.max(Math.round(end), width), total);
  return { from: to - width, to };
}

/**
 * 확대·축소(휠 · 핀치) — 기준점 `anchorFrac`(보이는 폭 안의 0–1 위치)에 있던 봉이 `targetFrac` 위치에 오도록 폭을 `factor` 배로.
 * 핀치는 두 손가락 중심이 움직이면 targetFrac 이 달라져 확대와 이동을 한 번에 한다. 결과는 `clampWindow` 에 그대로 넘길 end·span.
 */
export function zoomWindow(
  total: number,
  view: { from: number; to: number },
  anchorFrac: number,
  factor: number,
  targetFrac = anchorFrac,
  min = 10,
): { end: number; span: number } {
  const width = view.to - view.from;
  if (total <= 0 || width <= 0 || !Number.isFinite(factor) || factor <= 0) return { end: view.to, span: width };
  const span = Math.max(Math.min(min, total), Math.min(total, width * factor));
  const anchor = view.from + clamp01(anchorFrac) * width;
  const from = anchor - clamp01(targetFrac) * span;
  return { end: from + span, span };
}

/** 가로 드래그 이동 — 손가락/커서가 `dx` 픽셀 오른쪽으로 가면 과거 쪽(end 감소)으로. */
export function panEnd(startEnd: number, dx: number, step: number): number {
  return step > 0 ? startEnd - Math.round(dx / step) : startEnd;
}

function clamp01(v: number): number {
  return Math.min(1, Math.max(0, Number.isFinite(v) ? v : 0.5));
}

/** 터치 첫 움직임의 방향 판정 — 가로면 차트 이동, 세로면 페이지 스크롤에 양보, 문턱 안이면 아직 모름. */
export function gestureAxis(dx: number, dy: number, threshold = 8): 'pending' | 'x' | 'y' {
  if (Math.hypot(dx, dy) < threshold) return 'pending';
  return Math.abs(dx) > Math.abs(dy) ? 'x' : 'y';
}

export type Period = '3M' | '6M' | '1Y' | '1D' | '3D' | '5D' | 'ALL';

/** 시간틀에 맞는 기간 단추 — 일봉 = 달력 개월, 분봉 = 거래일 수. */
export function periodsFor(bars: readonly Bar[]): Period[] {
  return bars.some((b) => b.time) ? ['1D', '3D', '5D', 'ALL'] : ['3M', '6M', '1Y', 'ALL'];
}

export const PERIOD_LABEL: Readonly<Record<Period, string>> = { '3M': '3개월', '6M': '6개월', '1Y': '1년', '1D': '1일', '3D': '3일', '5D': '5일', ALL: '전체' };

/**
 * 기간 단추의 봉 수 — 마지막 봉에서 거꾸로 센다(서버 봉의 날짜만 본다, 봉을 만들지 않는다).
 * 일봉: 마지막 거래일에서 N개월 전 같은 날 이후의 봉. 분봉: 마지막 N개 거래일의 봉. 전체 = 모든 봉.
 */
export function periodSpan(bars: readonly Bar[], period: Period): number {
  const n = bars.length;
  if (n === 0 || period === 'ALL') return n;
  if (period === '1D' || period === '3D' || period === '5D') {
    const days = Number(period[0]);
    let seen = 0;
    let prev: string | null = null;
    for (let i = n - 1; i >= 0; i--) {
      if (bars[i].date !== prev) {
        prev = bars[i].date;
        seen += 1;
        if (seen > days) return n - 1 - i;
      }
    }
    return n;
  }
  const months = period === '3M' ? 3 : period === '6M' ? 6 : 12;
  const cutoff = monthsBefore(bars[n - 1].date, months);
  if (cutoff === null) return n;
  let count = 0;
  for (let i = n - 1; i >= 0 && bars[i].date > cutoff; i--) count += 1;
  return count;
}

/** "YYYY-MM-DD" 에서 N개월 전(말일 넘침은 그 달 말일로). 형식이 다르면 null. */
function monthsBefore(date: string, months: number): string | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(date);
  if (!m) return null;
  let y = Number(m[1]);
  let mo = Number(m[2]) - months;
  while (mo <= 0) {
    mo += 12;
    y -= 1;
  }
  const last = new Date(Date.UTC(y, mo, 0)).getUTCDate();
  const d = Math.min(Number(m[3]), last);
  return `${y}-${String(mo).padStart(2, '0')}-${String(d).padStart(2, '0')}`;
}

/** 가격 축 눈금(보기 좋은 간격 1·2·5×10^k). */
export function ticks(lo: number, hi: number, count = 5): number[] {
  if (!(hi > lo)) return [lo];
  const raw = (hi - lo) / count;
  const mag = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 5, 10].map((m) => m * mag).find((s) => s >= raw) ?? raw;
  const out: number[] = [];
  for (let t = Math.ceil(lo / step) * step; t <= hi + step * 1e-9; t += step) out.push(t);
  return out;
}

/**
 * 보이는 봉과 레벨의 가격 범위(위아래 여유 4%). 레벨은 보이는 봉 범위의 3배 밖이면 넣지 않는다(축이 눌려 봉이 사라지지 않게).
 * `near`(지지·저항·52주 고저 같은 참고 선)는 보이는 봉 범위의 1/4 안일 때만 넣는다 — 확대한 창에서 먼 참고 선이 축을 늘려
 * 봉을 눌러 버리지 않게(범위 밖 선은 그리지 않는다).
 */
export function priceRange(bars: readonly PlotBar[], levels: readonly number[], near: readonly number[] = []): { lo: number; hi: number } {
  if (bars.length === 0) return { lo: 0, hi: 1 };
  let lo = Math.min(...bars.map((b) => b.l));
  let hi = Math.max(...bars.map((b) => b.h));
  const span = hi - lo || Math.abs(hi) || 1;
  const [barLo, barHi] = [lo, hi];
  for (const [list, reach] of [
    [levels, 3],
    [near, 0.25],
  ] as const) {
    for (const p of list) {
      if (p >= barLo - span * reach && p <= barHi + span * reach) {
        lo = Math.min(lo, p);
        hi = Math.max(hi, p);
      }
    }
  }
  const pad = (hi - lo || span) * 0.04;
  return { lo: lo - pad, hi: hi + pad };
}

/** 서버 `cuts` 를 그릴 자리 — 단절 뒤 첫 거래일이 든 봉(주봉·월봉은 그 거래일을 품은 기간 봉). 화면은 위치만 찾는다(판정·계수 없음). */
export interface CutMark {
  index: number;
  date: string;
  text: string;
}

/**
 * `times` = 봉마다 시작(유닉스 초, 분봉) — 서버가 단절 뒤 첫 봉의 `row_ts` 를 주면 그 시각에 시작하는(또는 그 뒤 첫) 봉.
 * 없으면(일봉 · 옛 서버) 거래일로 찾는다.
 */
export function cutMarks(cuts: readonly ChartCut[] | null | undefined, bars: readonly Bar[], times: readonly number[] | null = null): CutMark[] {
  if (!cuts?.length || !bars.length) return [];
  const out: CutMark[] = [];
  for (const cut of cuts) {
    const index = placeAt(cut.trade_date, cut.row_ts, bars, times);
    // 보이는 첫 봉보다 앞선 단절은 그리지 않는다(창 밖).
    if (index < 0) continue;
    if (out.at(-1)?.index === index) continue;
    out.push({ index, date: cut.trade_date, text: cut.text ?? cut.reason });
  }
  return out;
}

/** 서버가 준 자리(거래일 · 분봉이면 그 첫 봉의 `row_ts`)가 든 봉 — 없으면 -1. */
function placeAt(tradeDate: string, rowTs: number | null, bars: readonly Bar[], times: readonly number[] | null): number {
  let index = -1;
  if (times !== null && times.length === bars.length && rowTs !== null) {
    // 분봉: 그 시각에 시작하는(또는 그 뒤 첫) 봉 — 보이는 봉 밖(앞)이면 그리지 않는다.
    const at = times.findIndex((t) => t >= rowTs);
    index = at > 0 || (at === 0 && times[0] === rowTs) ? at : -1;
  } else {
    // 봉 날짜(기간 봉은 그 기간의 첫 거래일)가 그 거래일 이하인 마지막 봉.
    for (let i = 0; i < bars.length && bars[i].date <= tradeDate; i += 1) index = i;
  }
  return index;
}

/** 큰 하루 변동 표지의 짧은 이름(서버 `break_marks[].status`) — 모르는 코드는 코드 그대로. */
export const BREAK_LABEL: Readonly<Record<string, string>> = {
  PENDING_VERIFICATION: '검증 대기',
  VERIFIED_REAL_MOVE: '검증됨',
  VERIFIED_DATA_ERROR: '데이터 오류',
  // 팩트체크 IDENTITY_CHANGE — 이 세션 앞의 같은 티커 봉은 다른 증권(티커 재사용·재편으로 소각된 옛 주식)이라 여기서 자른다(표지·단절 둘 다 이 코드).
  VERIFIED_IDENTITY_CHANGE: '회사 교체',
  ACTION_NOT_IN_LEDGER: '기업행위',
};

/** 서버 `break_marks` 를 그릴 자리 — 그 거래일(분봉은 그 세션 첫 봉)이 든 봉. 화면은 자리만 찾는다(판정 없음). */
export interface BreakPlace {
  index: number;
  mark: BreakMark;
}

export function breakPlaces(marks: readonly BreakMark[] | null | undefined, bars: readonly Bar[], times: readonly number[] | null = null): BreakPlace[] {
  if (!marks?.length || !bars.length) return [];
  const out: BreakPlace[] = [];
  for (const mark of marks) {
    const index = placeAt(mark.trade_date, mark.row_ts, bars, times);
    // 일봉은 그 거래일의 봉에만(기간 봉은 그 거래일을 품은 봉) — 창 앞은 그리지 않는다.
    if (index < 0) continue;
    out.push({ index, mark });
  }
  return out;
}

/** 표지 하나의 설명 줄(서버 글자) — 판정이 있으면 근거 요약·종류·신뢰도·주소. */
export function breakLines(mark: BreakMark): string[] {
  const head = `${BREAK_LABEL[mark.status] ?? mark.status}${mark.close_ratio !== null ? ` · 종가 비 ${mark.close_ratio}` : ''}`;
  const out = [head];
  if (mark.text) out.push(mark.text);
  const v = mark.verdict;
  if (v) {
    if (v.evidence_summary) out.push(v.evidence_summary);
    const meta = [v.evidence_kind, v.confidence ? `신뢰도 ${v.confidence}` : null, v.checked_at ? `확인 ${v.checked_at.slice(0, 10)}` : null].filter(Boolean);
    if (meta.length) out.push(meta.join(' · '));
    if (v.evidence_url) out.push(v.evidence_url);
  }
  return out;
}

/** 가격 기준 한 줄(서버 글자 우선) — 옛 서버(기준 미표기)면 null. */
export function priceBasisLine(basis: PriceBasis | null | undefined): string | null {
  if (!basis) return null;
  const head = basis.text ?? basis.code;
  return basis.blank_reason ? `${head} — ${basis.blank_reason}` : head;
}

/**
 * 거래량 · CVD 축 글자 — 정수 주 수를 짧은 단위로(소수 없음). 국장 = 만 · 억 · 조, 미장 = K · M · B.
 * 단위 안 자릿수는 세 자리 유효숫자까지(2.35억 · 235M), 1만(1K) 아래는 그대로.
 */
export function compactCount(v: number, kr: boolean): string {
  if (!Number.isFinite(v)) return '';
  const sign = v < 0 ? '−' : '';
  const a = Math.abs(v);
  const units: readonly (readonly [number, string])[] = kr
    ? [[1e12, '조'], [1e8, '억'], [1e4, '만']]
    : [[1e9, 'B'], [1e6, 'M'], [1e3, 'K']];
  for (const [size, name] of units) {
    if (a >= size) {
      const n = a / size;
      const digits = n >= 100 ? 0 : n >= 10 ? 1 : 2;
      return `${sign}${Number(n.toFixed(digits)).toString()}${name}`;
    }
  }
  return `${sign}${Math.round(a)}`;
}

/**
 * MACD 축 자릿수 — 가격 자릿수(`priceDigits`) 이상, 값의 크기가 작으면 유효숫자 세 자리가 보이게 늘린다(최대 6).
 * 값이 하나도 없으면 가격 자릿수.
 */
export function oscDecimals(series: readonly (readonly (number | null)[])[], priceDigits: number): number {
  let top = 0;
  for (const s of series) for (const v of s) if (v !== null && Number.isFinite(v)) top = Math.max(top, Math.abs(v));
  if (top === 0) return priceDigits;
  const need = top >= 100 ? 0 : top >= 10 ? 1 : top >= 1 ? 2 : Math.min(6, Math.ceil(-Math.log10(top)) + 2);
  return Math.min(6, Math.max(priceDigits, need));
}
