/**
 * 차트 패턴(Rust `stock_data::screen::patterns::lines` → 차트 겹침 `overlays.patterns`) — 관측 전용.
 * 일봉 스캔 검출기가 형성 봉에서 그은 두 선(시작·형성·끝 세 점)과 닿은 스윙, 그 뒤 종가 이탈은 서버 값 그대로다(화면은 만들지 않는다).
 * 매매 신호·점수·주문 입력이 아니다(`role: OBSERVE_ONLY`). 일봉이 아니거나 계산을 못 했으면 `items = null` + `blank_reason`.
 */
import { boolOrNull, fail, has, list, num, numOrNull, obj, oneOf, opt, str, strOrNull, type Obj } from './guard';

const STATES = ['ACTIVE', 'BROKEN_UP', 'BROKEN_DOWN', 'EXPIRED'] as const;
export type PatternState = (typeof STATES)[number];

/** 선 위 한 점 — 봉 이름표(일봉 "YYYY-MM-DD")와 그 자리 선 값(가격이 아닌 통계, 수). */
export interface PatternPoint {
  at: string | null;
  level: number | null;
}

export interface PatternLine {
  /** [시작(보이는 첫 봉에서 잘릴 수 있음), 형성 봉, 끝(이탈·소멸·마지막 봉)]. */
  points: PatternPoint[];
  /** 선이 맞춰진 스윙(보이는 구간 안만). */
  touches: PatternPoint[];
}

export interface PatternBreak {
  at: string | null;
  direction: 'UP' | 'DOWN';
  close: number | null;
  line: number | null;
  bars_ago: number;
}

export interface ChartPattern {
  code: string;
  engine: string;
  state: PatternState;
  formed_at: string | null;
  bars_since_formed: number;
  start_clipped: boolean;
  upper: PatternLine;
  lower: PatternLine;
  break: PatternBreak | null;
}

export interface ChartPatterns {
  rule_version: string | null;
  role: string | null;
  lookback: number | null;
  break_pct: number | null;
  items: ChartPattern[] | null;
  blank_reason: string | null;
}

function point(value: unknown, path: string): PatternPoint {
  const x = obj(value, path);
  return { at: strOrNull(opt(x, 'at'), `${path}.at`), level: numOrNull(opt(x, 'level'), `${path}.level`) };
}

function line(value: unknown, path: string): PatternLine {
  const x = obj(value, path);
  const points = list(has(x, 'points', path), `${path}.points`, point);
  if (points.length !== 3) fail(`${path}.points`, '세 점(시작·형성·끝)', value);
  return { points, touches: list(has(x, 'touches', path), `${path}.touches`, point) };
}

function item(value: unknown, path: string): ChartPattern {
  const x: Obj = obj(value, path);
  const brk = opt(x, 'break');
  return {
    code: str(has(x, 'code', path), `${path}.code`),
    engine: str(has(x, 'engine', path), `${path}.engine`),
    state: oneOf(has(x, 'state', path), `${path}.state`, STATES),
    formed_at: strOrNull(opt(x, 'formed_at'), `${path}.formed_at`),
    bars_since_formed: num(has(x, 'bars_since_formed', path), `${path}.bars_since_formed`),
    start_clipped: boolOrNull(opt(x, 'start_clipped'), `${path}.start_clipped`) ?? false,
    upper: line(has(x, 'upper', path), `${path}.upper`),
    lower: line(has(x, 'lower', path), `${path}.lower`),
    break:
      brk === null
        ? null
        : (() => {
            const b = obj(brk, `${path}.break`);
            return {
              at: strOrNull(opt(b, 'at'), `${path}.break.at`),
              direction: oneOf(has(b, 'direction', `${path}.break`), `${path}.break.direction`, ['UP', 'DOWN'] as const),
              close: numOrNull(opt(b, 'close'), `${path}.break.close`),
              line: numOrNull(opt(b, 'line'), `${path}.break.line`),
              bars_ago: num(has(b, 'bars_ago', `${path}.break`), `${path}.break.bars_ago`),
            };
          })(),
  };
}

/** `overlays.patterns` — 옛 서버(키 없음)면 null. */
export function parseChartPatterns(value: unknown, path: string): ChartPatterns | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const items = opt(o, 'items');
  return {
    rule_version: strOrNull(opt(o, 'rule_version'), `${path}.rule_version`),
    role: strOrNull(opt(o, 'role'), `${path}.role`),
    lookback: numOrNull(opt(o, 'lookback'), `${path}.lookback`),
    break_pct: numOrNull(opt(o, 'break_pct'), `${path}.break_pct`),
    items: items === null ? null : list(items, `${path}.items`, item),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${path}.blank_reason`),
  };
}
