/**
 * 차트 범례(트레이딩뷰식 — 차트 왼쪽 위, 2026-10-07 대표님 A안) — 켜진 겹쳐 보기마다 한 줄: 이름 · 인자 · 그 봉의 값.
 * 값은 서버 겹침 값(`overlays.*`)을 그대로 옮긴다. 새 계산·판정을 하지 않는다(창 길이·근거 개수·서버 문장만).
 * 봉 위치 `index` = 십자선이 가리킨 봉(없으면 마지막 봉) — 이동평균·볼린저처럼 봉마다 값이 있는 것만 따라 움직인다.
 */
import type { ChartOverlays } from '../../data/instrument';
import type { OverlayShow } from './CandleChart.svelte';
import { patternLegend } from './patterns';
import { focused, setupLegend } from './setups';
import { numberText, priceText } from './view';

export type OverlayKey = keyof OverlayShow;

export interface LegendValue {
  text: string;
  /** 선 색(CSS 값) — 이동평균 창별 색처럼 값마다 다른 것만. */
  color?: string;
  /** 셋업 검색에서 고른 셋업의 줄(굵게). */
  strong?: boolean;
}

export interface LegendRow {
  key: OverlayKey;
  name: string;
  args: string;
  values: LegendValue[];
}

/** 지표 창의 묶음(정민님 10-19 확정 시안) — 무엇을 그리는지로 나눈다. 셋업 · 구조가 맨 위. */
export type IndicatorGroup = '셋업 · 구조' | '가격대' | '추세 · 밴드' | '보조 지표';

/** 묶음 순서와 그리는 자리. */
export const INDICATOR_GROUPS: readonly { name: IndicatorGroup; place: string }[] = [
  { name: '셋업 · 구조', place: '차트 위' },
  { name: '가격대', place: '차트 위' },
  { name: '추세 · 밴드', place: '차트 위' },
  { name: '보조 지표', place: '아래 칸' },
];

export interface IndicatorDef {
  key: OverlayKey;
  label: string;
  group: IndicatorGroup;
  /** 지표 창 줄의 짧은 인자(창 길이 · 그리는 것) — 설명 문장은 `desc`(툴팁). */
  param: string;
  /** 무엇을 그리고 어떻게 읽나(서버 규칙 이름 그대로) — 지표 창에서는 툴팁. */
  desc: string;
}

/** 지표 창 한 줄 — 정의 + 지금 켜짐 + 그릴 값이 없는 사유(서버, 있으면 끌 수 없다) + 서버가 밝힌 역할(`role`, 관측 표지). */
export interface IndicatorItem extends IndicatorDef {
  on: boolean;
  off: string | null;
  /** 서버 겹침의 `role`(예: `OBSERVE_ONLY` = 러너가 읽지 않음) — 밝히지 않은 겹침은 null. */
  observe: string | null;
}

export const INDICATORS: readonly IndicatorDef[] = [
  { key: 'setups', label: '셋업', group: '셋업 · 구조', param: 'E · X · H · 영역', desc: '러너가 매매하는 셋업 — 최근 60봉을 레이크와 같은 규칙으로 판정해 진입선(E)·무효선 X(종가로 깨면 셋업 틀림 — 그날 청산)·하드 손절 H(X 아래, 장중 닿으면 즉시 청산)와 판정 기하, 마지막 판정 뒤 5봉으로 상태(일봉)' },
  { key: 'structure', label: '구조 표식', group: '셋업 · 구조', param: 'BOS · CHoCH', desc: 'BOS·CHoCH·스윕·추세선 돌파·동일 고저' },
  { key: 'swings', label: '스윙 선', group: '셋업 · 구조', param: '확정 스윙', desc: '가장 가까운 확정 스윙 고점·저점' },
  { key: 'patterns', label: '차트 패턴', group: '셋업 · 구조', param: '삼각 · 쐐기 · 채널', desc: '삼각형·쐐기·채널 7종(일봉 스캔 검출기) — 매매 규칙 아님' },
  { key: 'profile', label: '매물대', group: '가격대', param: '가격대별 거래량', desc: '가격대별 거래량 — 가장 진한 칸이 거래 집중 가격' },
  { key: 'zones', label: '지지·저항 존', group: '가격대', param: '스윙 · 거래 군집', desc: '스윙·거래 군집으로 만든 띠 — 진할수록 근거가 많고, 점선은 이탈·역할 전환' },
  { key: 'orderBlocks', label: '오더블록', group: '가격대', param: '살아 있는 것', desc: '큰 이탈 직전 반대 봉의 가격대(살아 있는 것만)' },
  { key: 'fvg', label: 'FVG', group: '가격대', param: '미체결 갭', desc: '세 봉 사이 가격 공백(살아 있는 것만, 일봉은 주봉 포함)' },
  { key: 'range', label: '252세션 고저', group: '가격대', param: '252세션', desc: '52주 최고·최저 수평선' },
  { key: 'ma', label: '이동평균', group: '추세 · 밴드', param: '서버 창', desc: '종가 단순 이동평균(서버 창)' },
  { key: 'ema', label: '지수 이동평균', group: '추세 · 밴드', param: '8 · 14 · 21 · 55', desc: '최근 값에 더 무게를 둔 이동평균(8·14·21·55)' },
  { key: 'bollinger', label: '볼린저 밴드', group: '추세 · 밴드', param: '20 · 2', desc: '20봉 평균 ± 표준편차 2' },
  { key: 'vwap', label: '세션 VWAP', group: '추세 · 밴드', param: '세션 · 분봉', desc: '분봉 — 그 세션 첫 봉부터 거래량으로 가중한 평균가(러너의 장중 근거와 같은 계산)' },
  { key: 'vwapBands', label: 'VWAP 띠', group: '추세 · 밴드', param: '± 1 · 2', desc: '분봉 — 세션 VWAP ± 거래량 가중 표준편차 1·2' },
  { key: 'avwap', label: '앵커드 VWAP', group: '추세 · 밴드', param: '앵커', desc: '고른 날부터의 거래량 가중 평균가 — 갭 날 · 스윙 저점 · 52주 최고가 날 · 직접 고른 봉([앵커 VWAP])' },
  { key: 'rsi', label: 'RSI', group: '보조 지표', param: '14', desc: '와일더 RSI 14 — 가격 아래 칸, 70·30 기준선' },
  { key: 'macd', label: 'MACD', group: '보조 지표', param: '12 · 26 · 9', desc: '12·26·9 — 선 · 시그널 · 막대(= MACD − 시그널), 가격 아래 칸' },
  { key: 'cvd', label: 'CVD', group: '보조 지표', param: '체결 누적', desc: '누적 거래량 델타(매수 − 매도 거래량) 캔들 — 채운 봉 = 실측(소켓 체결 기록), 속 빈 봉 = 근사(하위 봉 양봉 · 음봉), 기간마다 0부터' },
];

/** 가격 아래 칸에 따로 그리는 지표 — 값은 그 칸 왼쪽 위 이름표에(가격 범례에 줄을 만들지 않는다). */
export const PANE_KEYS: readonly OverlayKey[] = ['rsi', 'macd', 'cvd'];

const at = (xs: readonly (number | null)[] | undefined, i: number | null): number | null =>
  xs && i !== null && i >= 0 && i < xs.length ? (xs[i] ?? null) : null;

const num = (v: number | null): string => (v === null ? '—' : numberText(v));

/** 앵커드 VWAP 앵커 종류 → 범례 이름(서버 `anchor_kind` — 표시 형식만). */
const AVWAP_NAME: Readonly<Record<string, string>> = { GAP_DAY: '갭 날', SWING_LOW: '스윙 저점', HIGH_52W: '52주 최고가 날', PICKED: '고른 봉', EARNINGS: '실적일' };

/** 켜진 겹쳐 보기의 범례 줄 — 순서는 지표 창 순서, 값이 없는 겹침은 줄을 만들지 않는다(사유는 지표 창에). */
export function legendRows(ov: ChartOverlays | null, show: OverlayShow, index: number | null, unit = '봉', setupFocus: string | null = null): LegendRow[] {
  if (!ov) return [];
  const rows: LegendRow[] = [];
  for (const def of INDICATORS) {
    if (!show[def.key] || PANE_KEYS.includes(def.key)) continue;
    const row = rowFor(def, ov, index, unit, setupFocus);
    if (row) rows.push(row);
  }
  return rows;
}

function rowFor(def: IndicatorDef, ov: ChartOverlays, i: number | null, unit: string, setupFocus: string | null): LegendRow | null {
  const base = { key: def.key, name: def.label };
  switch (def.key) {
    case 'ma':
      return ov.ma.length
        ? { ...base, args: `${ov.ma.map((m) => m.window).join('·')}${unit}`, values: ov.ma.map((m) => ({ text: num(at(m.values, i)), color: `var(--ma-${m.window}, var(--ink2))` })) }
        : null;
    case 'ema':
      return ov.ema.length
        ? { ...base, args: `${ov.ema.map((m) => m.window).join('·')}${unit}`, values: ov.ema.map((m) => ({ text: num(at(m.values, i)), color: `var(--ema-${m.window}, var(--ink2))` })) }
        : null;
    case 'bollinger': {
      const b = ov.bollinger;
      return b
        ? { ...base, args: `${b.window} ${b.num_std}`, values: [{ text: `위 ${num(at(b.upper, i))}` }, { text: `중 ${num(at(b.mid, i))}` }, { text: `아래 ${num(at(b.lower, i))}` }] }
        : null;
    }
    case 'range': {
      const r = ov.range_52w;
      if (!r || r.high === null) return null;
      const pos = r.position_pct !== null ? [{ text: `범위의 ${r.position_pct.toFixed(1)}% 지점` }] : [];
      return { ...base, args: `${r.sessions ?? 252}`, values: [{ text: `고 ${priceText(r.high)}` }, { text: `저 ${priceText(r.low)}` }, ...pos] };
    }
    case 'zones': {
      const z = ov.zones;
      if (!z || !(z.supports.length || z.resistances.length)) return null;
      const s = z.supports[0];
      const r = z.resistances[0];
      const values: LegendValue[] = [];
      if (r) values.push({ text: `저항 ${priceText(r.lo)}–${priceText(r.hi)}`, color: 'var(--level-res, var(--crit))' });
      if (s) values.push({ text: `지지 ${priceText(s.lo)}–${priceText(s.hi)}`, color: 'var(--level-sup, var(--ok))' });
      return { ...base, args: `위 ${z.resistances.length} · 아래 ${z.supports.length}`, values };
    }
    case 'profile': {
      const v = ov.volume_profile;
      const bins = v?.bins;
      if (!v || !bins?.length) return null;
      const poc = v.poc_index !== null ? bins[v.poc_index] : null;
      return { ...base, args: v.bars_used !== null ? `최근 ${v.bars_used}봉` : '', values: poc ? [{ text: `거래 집중 ${num(poc.lo)}–${num(poc.hi)}` }] : [] };
    }
    case 'vwap': {
      const v = ov.vwap?.session;
      return v ? { ...base, args: ov.vwap?.resolution === 'M5' ? '5분봉' : '1분봉', values: [{ text: num(at(v.values, i)) }] } : null;
    }
    case 'vwapBands': {
      const v = ov.vwap?.session;
      return v ? { ...base, args: '±1σ ±2σ', values: [{ text: `+1σ ${num(at(v.upper_1, i))}` }, { text: `−1σ ${num(at(v.lower_1, i))}` }] } : null;
    }
    case 'avwap': {
      const drawn = ov.avwap.filter((a) => a.series);
      return drawn.length
        ? { ...base, args: '', values: drawn.map((a) => ({ text: `${AVWAP_NAME[a.anchor_kind] ?? a.anchor_kind}${a.anchor_at ? ` ${a.anchor_at}` : ''} ${num(at(a.series ?? undefined, i))}`, strong: a.anchor_kind === 'PICKED' })) }
        : null;
    }
    case 'swings': {
      const w = ov.swings;
      if (!w?.pivots) return null;
      return { ...base, args: '', values: [{ text: `저항 ${priceText(w.resistance)}` }, { text: `지지 ${priceText(w.support)}` }] };
    }
    case 'patterns': {
      const items = ov.patterns?.items;
      return items?.length ? { ...base, args: '', values: items.map((p) => ({ text: patternLegend(p) })) } : null;
    }
    case 'setups': {
      const items = ov.setups?.items;
      return items?.length ? { ...base, args: '', values: items.map((s) => (focused(s, setupFocus) ? { text: setupLegend(s), strong: true } : { text: setupLegend(s) })) } : null;
    }
    case 'structure': {
      const s = ov.structure;
      if (!s || s.blank_reason) return null;
      const last = s.breaks.at(-1);
      const values: LegendValue[] = last ? [{ text: `최근 ${last.type} ${priceText(last.level)}${last.at ? ` · ${last.at}` : ''}` }] : [];
      if (s.sweeps.length) values.push({ text: `스윕 ${s.sweeps.length}` });
      return values.length ? { ...base, args: '', values } : null;
    }
    case 'orderBlocks': {
      const live = ov.structure?.order_blocks.filter((b) => b.state === 'ACTIVE') ?? [];
      return live.length ? { ...base, args: '', values: [{ text: `살아 있는 ${live.length}개` }] } : null;
    }
    case 'fvg': {
      const live = ov.structure?.fair_value_gaps.filter((g) => g.state === 'OPEN' || g.state === 'TOUCHED') ?? [];
      return live.length ? { ...base, args: '', values: [{ text: `열린 ${live.length}개` }] } : null;
    }
  }
  return null;
}
