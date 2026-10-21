/**
 * `ui.setup_performance.v1` — DESK-1018 §3.6 C8 셋업 성과판: 자동매매 › 복기·검증. 생산자 = `stock-surface`
 * `GET /api/v1/runtime/setup-performance?market=KR|US&period=`(요청 때 판독 — `surface_http/runtime/setup_performance.rs`).
 *
 * 규칙(정민님 2026-10-12, 리드 2026-10-18)
 * - 두 덩어리, 숫자 하나로 섞지 않는다: 위 = 검색식 선정력(S1, 무작위 대비), 아래 = 러너 계좌별 실체결 원장. 일봉 하네스 R 은 싣지 않는다.
 * - 선정력은 서버가 읽을 계약 산출물이 없다 — `selection_power` = null + 사유, 화면은 계약 공백으로 적고 측정 방법(`selection_power_method`)만 옮긴다.
 * - 실체결 행의 성과 · 판정 · 표본은 리뷰 귀속 커널의 한 묶음과 같은 모양(`attribution.ts` 파서 그대로). 값은 서버 것 그대로.
 */
import { has, list, nullableObj, num, obj, oneOf, opt, parseEnvelope, str, strOrNull, type Envelope, type Obj } from './guard';
import { REVIEW_PERIODS, parseBarSource, parsePath, parsePerformance, parseVerdict, type AttributionData, type EntryPath, type Performance, type ReviewPeriod, type Verdict } from './attribution';

export const SETUP_PERFORMANCE_SCHEMA = 'ui.setup_performance.v1';

const MARKETS = ['KR', 'US'] as const;
/** 계좌 종류(서버 `venue`) — 퇴역한 Shadow 장부(옛 행) · 모의 · 실거래 순. */
export const VENUES = ['SHADOW', 'KIS_PAPER', 'LIVE_DRY_RUN', 'LIMITED_LIVE', 'PRODUCTION_LIVE', 'REPLAY'] as const;

export interface BoardRow {
  path: EntryPath;
  /** 셋업 쌍의 셋업 · 타이밍(`C3_SMA50_FIRST_TOUCH` · `T4`) — 셋업 쌍이 아닌 경로는 null + 사유. */
  setup: string | null;
  setup_blank_reason: string | null;
  timing: string | null;
  timing_blank_reason: string | null;
  /** 이 경로를 거래한 패키지들. */
  packages: string[];
  performance: Performance;
  /** 기대값 판정(양 · 음) — 표본 부족이면 `INSUFFICIENT_SAMPLE`. */
  verdicts: Verdict[];
  sample: { eligible: number; required: number };
}

export interface BoardAccount {
  account_id: string | null;
  venue: string;
  currency: string | null;
  open_lots: number;
  closed_lots: number;
  total: BoardRow | null;
  total_blank_reason: string | null;
  rows: BoardRow[];
}

export interface SetupPerformance {
  market: (typeof MARKETS)[number];
  period: { code: ReviewPeriod; dates: { market: string; from: string | null; to: string | null }[]; basis: string };
  /** 검색식 선정력 — 서버가 읽을 계약 산출물이 생기기 전까지 null + 사유. */
  selection_power: Record<string, unknown> | null;
  selection_power_blank_reason: string | null;
  /** 선정력이 무엇을 재는가와 연구 출처(숫자는 옮기지 않음). */
  selection_power_method: {
    measure: string;
    control: string;
    text: string;
    research: { document: string; script: string; markets: string[]; run: string };
  };
  fills: {
    basis: string;
    r_basis: string;
    sample_gate: { required: number; rule: string };
    accounts: BoardAccount[];
    accounts_blank_reason: string | null;
  };
  bars: AttributionData['bars'];
  gaps: { field: string; code: string; reason: string; owed_by: string }[];
  row_defects: { table: string; key: string; reason: string }[];
  blank_reason: string | null;
}

export type SetupPerformanceEnvelope = Envelope<typeof SETUP_PERFORMANCE_SCHEMA, SetupPerformance>;

const s = (o: Obj, k: string, p: string) => str(has(o, k, p), `${p}.${k}`);
const sn = (o: Obj, k: string, p: string) => strOrNull(opt(o, k), `${p}.${k}`);
const n = (o: Obj, k: string, p: string) => num(has(o, k, p), `${p}.${k}`);

function row(value: unknown, p: string): BoardRow {
  const o = obj(value, p);
  const sample = obj(has(o, 'sample', p), `${p}.sample`);
  return {
    path: parsePath(has(o, 'path', p), `${p}.path`),
    setup: strOrNull(has(o, 'setup', p), `${p}.setup`),
    setup_blank_reason: sn(o, 'setup_blank_reason', p),
    timing: strOrNull(has(o, 'timing', p), `${p}.timing`),
    timing_blank_reason: sn(o, 'timing_blank_reason', p),
    packages: list(has(o, 'packages', p), `${p}.packages`, (x, xp) => str(x, xp)),
    performance: parsePerformance(has(o, 'performance', p), `${p}.performance`),
    verdicts: list(has(o, 'verdicts', p), `${p}.verdicts`, parseVerdict),
    sample: { eligible: n(sample, 'eligible', `${p}.sample`), required: n(sample, 'required', `${p}.sample`) },
  };
}

function account(value: unknown, p: string): BoardAccount {
  const o = obj(value, p);
  return {
    account_id: strOrNull(has(o, 'account_id', p), `${p}.account_id`),
    venue: s(o, 'venue', p),
    currency: strOrNull(has(o, 'currency', p), `${p}.currency`),
    open_lots: n(o, 'open_lots', p),
    closed_lots: n(o, 'closed_lots', p),
    total: nullableObj(has(o, 'total', p), `${p}.total`, (x, xp) => row(x, xp)),
    total_blank_reason: sn(o, 'total_blank_reason', p),
    rows: list(has(o, 'rows', p), `${p}.rows`, row),
  };
}

export function parseSetupPerformance(raw: unknown): SetupPerformanceEnvelope {
  return parseEnvelope(raw, SETUP_PERFORMANCE_SCHEMA, (value, path) => {
    const o = obj(value, path);
    const period = obj(has(o, 'period', path), `${path}.period`);
    const pp = `${path}.period`;
    const method = obj(has(o, 'selection_power_method', path), `${path}.selection_power_method`);
    const mp = `${path}.selection_power_method`;
    const research = obj(has(method, 'research', mp), `${mp}.research`);
    const rp = `${mp}.research`;
    const fills = obj(has(o, 'fills', path), `${path}.fills`);
    const fp = `${path}.fills`;
    const gate = obj(has(fills, 'sample_gate', fp), `${fp}.sample_gate`);
    const power = has(o, 'selection_power', path);
    return {
      market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
      period: {
        code: oneOf(has(period, 'code', pp), `${pp}.code`, REVIEW_PERIODS),
        dates: list(has(period, 'dates', pp), `${pp}.dates`, (d, dp) => {
          const x = obj(d, dp);
          return { market: s(x, 'market', dp), from: strOrNull(has(x, 'from', dp), `${dp}.from`), to: strOrNull(has(x, 'to', dp), `${dp}.to`) };
        }),
        basis: s(period, 'basis', pp),
      },
      selection_power: power === null ? null : obj(power, `${path}.selection_power`),
      selection_power_blank_reason: sn(o, 'selection_power_blank_reason', path),
      selection_power_method: {
        measure: s(method, 'measure', mp),
        control: s(method, 'control', mp),
        text: s(method, 'text', mp),
        research: {
          document: s(research, 'document', rp),
          script: s(research, 'script', rp),
          markets: list(has(research, 'markets', rp), `${rp}.markets`, (x, xp) => str(x, xp)),
          run: s(research, 'run', rp),
        },
      },
      fills: {
        basis: s(fills, 'basis', fp),
        r_basis: s(fills, 'r_basis', fp),
        sample_gate: { required: n(gate, 'required', `${fp}.sample_gate`), rule: s(gate, 'rule', `${fp}.sample_gate`) },
        accounts: list(has(fills, 'accounts', fp), `${fp}.accounts`, account),
        accounts_blank_reason: sn(fills, 'accounts_blank_reason', fp),
      },
      bars: list(has(o, 'bars', path), `${path}.bars`, parseBarSource),
      gaps: list(has(o, 'gaps', path), `${path}.gaps`, (g, gp) => {
        const x = obj(g, gp);
        return { field: s(x, 'field', gp), code: s(x, 'code', gp), reason: s(x, 'reason', gp), owed_by: s(x, 'owed_by', gp) };
      }),
      row_defects: list(has(o, 'row_defects', path), `${path}.row_defects`, (d, dp) => {
        const x = obj(d, dp);
        return { table: s(x, 'table', dp), key: s(x, 'key', dp), reason: s(x, 'reason', dp) };
      }),
      blank_reason: sn(o, 'blank_reason', path),
    };
  });
}
