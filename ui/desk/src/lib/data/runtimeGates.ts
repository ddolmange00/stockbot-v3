/**
 * `ui.runtime_gates.v1` — 러너 게이트 미리보기 지금(정합 5): 진입을 기다리는 후보마다, 지금 트리거되면 러너 계획기의 게이트 0–5 가
 * 무엇이라 하는지 — 그 시장 기본(모의) 계좌 기준, 혼자(같은 틱의 다른 트리거 없음), 중재(게이트 6)·주문 전.
 * 생산자 = `stock-surface` `GET /api/v1/runtime/gates?market=KR|US`(요청 때 판독 — `surface_http/runtime/gates.rs`,
 * 기록 = 러너 `runner_observations.v1` 의 `GATE_PREVIEW` 행, 판정 = `composition/gate_preview.rs`).
 *
 * 규칙
 * - `preview` null = 읽은 기간에 기준 기록이 없음(모름) — 빈 `items`("기다리는 후보 없음")와 다르다. 가드는 null 을 빈 목록으로 바꾸지 않는다.
 * - 항목의 `at` = 그 판정이 마지막으로 적힌 시각. 러너는 `every_s` 마다 보지만 판정이 바뀐 것만 적고, 통과 수치는 `refresh_s` 마다 다시 적는다.
 * - 값은 러너의 말 그대로(게이트 번호 · §15 사유 · 조건 원문 · 크기 숫자). 화면은 다시 판정하지 않는다.
 */
import {
  blankReasonRequired,
  has,
  intOrNull,
  list,
  numOrNull,
  obj,
  oneOf,
  opt,
  parseEnvelope,
  str,
  strOrNull,
  timeOrNull,
  type Envelope,
  type Obj,
} from './guard';

export const GATES_SCHEMA = 'ui.runtime_gates.v1';

const MARKETS = ['KR', 'US'] as const;

/** 판정 갈래(서버 `detail.outcome`) — 모르는 값은 null(그대로 그리지 않고 원문 코드로 말한다). */
export const GATE_VERDICTS = ['REFUSED', 'PASS', 'NOT_PREVIEWED'] as const;
export type GateVerdict = (typeof GATE_VERDICTS)[number];

/** 통과한 요청의 크기(러너 계획기 `Sized` 의 숫자 그대로 — 돈·가격은 그 단위의 소수 문자열, 배수는 ppm). */
export interface GateSized {
  qty: number | null;
  limit: string | null;
  sector: string | null;
  budget_1r: string | null;
  final_mult_ppm: number | null;
  axes_ppm: { axis: string; ppm: string }[];
  fee_budget: string | null;
  requested: string | null;
  exposure: string | null;
  loss: string | null;
  /** ADV 상한 주식 수 — null = ADV 없음(자르지 않음). */
  adv_cap_qty: number | null;
  /** 관측 없이 통과한 게이트(`SPREAD` · `VI` · `DESIGNATION`). */
  unobserved: string[];
  /** 셋업 사다리의 계획 단 수(진입 포함) — 사다리가 아니면 null. */
  ladder_tranches: number | null;
}

export interface GateItem {
  candidate_id: string;
  account: string | null;
  instrument: string | null;
  /** 배포의 거래소 기호 — 종목분석 화면이 맞춰 보는 값. */
  symbol: string | null;
  name: string | null;
  /** 이 판정이 마지막으로 적힌 시각. */
  at: string | null;
  verdict: GateVerdict | null;
  /** 판정 코드(`GATE_<n>` · §15 사유 · 조건 코드 / `PASS` / `NOT_PREVIEWED` · 그 코드). */
  codes: string[];
  /** 막은 게이트 번호(`2` `3` `4` `4T` `5`). */
  gate: string | null;
  /** §15 사유. */
  reason: string | null;
  quality: string | null;
  /** 계획기 조건 원문. */
  condition: string | null;
  sized: GateSized | null;
  not_previewed: { code: string; why: string } | null;
  /** 초안을 만든 대기 판단의 시각. */
  source_decided_at: string | null;
}

export interface GatesPreview {
  baseline_at: string | null;
  written_at: string | null;
  every_s: number | null;
  refresh_s: number | null;
  counts: { by_verdict: Record<string, number>; by_gate: Record<string, number> };
  items: GateItem[];
}

export interface GatesData {
  market: (typeof MARKETS)[number];
  /** null = 읽은 기간에 기준 기록 없음(모름 — 사유 = blank_reason). */
  preview: GatesPreview | null;
  recorder: { at: string | null; counts: Record<string, unknown> | null } | null;
  read: { files: number; truncated: number; unreadable: { file: string; reason: string }[] };
  blank_reason: string | null;
}

export type GatesEnvelope = Envelope<typeof GATES_SCHEMA, GatesData>;

const strs = (value: unknown, path: string): string[] =>
  value === null || value === undefined ? [] : list(value, path, (v, p) => str(v, p));

function counts(value: unknown, path: string): Record<string, number> {
  if (value === null || value === undefined) return {};
  const o = obj(value, path);
  const out: Record<string, number> = {};
  for (const [k, v] of Object.entries(o)) {
    const n = intOrNull(v, `${path}.${k}`);
    if (n !== null) out[k] = n;
  }
  return out;
}

function sized(d: Obj, path: string): GateSized {
  return {
    qty: intOrNull(opt(d, 'qty') ?? null, `${path}.qty`),
    limit: strOrNull(opt(d, 'limit') ?? null, `${path}.limit`),
    sector: strOrNull(opt(d, 'sector') ?? null, `${path}.sector`),
    budget_1r: strOrNull(opt(d, 'budget_1r') ?? null, `${path}.budget_1r`),
    final_mult_ppm: intOrNull(opt(d, 'final_mult_ppm') ?? null, `${path}.final_mult_ppm`),
    axes_ppm: list(opt(d, 'axes_ppm') ?? [], `${path}.axes_ppm`, (v, p) => {
      const a = obj(v, p);
      return { axis: str(has(a, 'axis', p), `${p}.axis`), ppm: str(has(a, 'ppm', p), `${p}.ppm`) };
    }),
    fee_budget: strOrNull(opt(d, 'fee_budget') ?? null, `${path}.fee_budget`),
    requested: strOrNull(opt(d, 'requested') ?? null, `${path}.requested`),
    exposure: strOrNull(opt(d, 'exposure') ?? null, `${path}.exposure`),
    loss: strOrNull(opt(d, 'loss') ?? null, `${path}.loss`),
    adv_cap_qty: intOrNull(opt(d, 'adv_cap_qty') ?? null, `${path}.adv_cap_qty`),
    unobserved: strs(opt(d, 'unobserved'), `${path}.unobserved`),
    ladder_tranches: intOrNull(opt(d, 'ladder_tranches') ?? null, `${path}.ladder_tranches`),
  };
}

function parseItem(value: unknown, path: string): GateItem {
  const o = obj(value, path);
  const dp = `${path}.detail`;
  const d = obj(has(o, 'detail', path), dp);
  const outcome = strOrNull(opt(d, 'outcome') ?? null, `${dp}.outcome`);
  const verdict = (GATE_VERDICTS as readonly string[]).includes(outcome ?? '') ? (outcome as GateVerdict) : null;
  return {
    candidate_id: str(has(o, 'candidate_id', path), `${path}.candidate_id`),
    account: strOrNull(has(o, 'account', path), `${path}.account`),
    instrument: strOrNull(has(o, 'instrument', path), `${path}.instrument`),
    symbol: strOrNull(opt(o, 'symbol') ?? null, `${path}.symbol`),
    name: strOrNull(opt(o, 'name') ?? null, `${path}.name`),
    at: timeOrNull(has(o, 'at', path), `${path}.at`),
    verdict,
    codes: strs(opt(o, 'codes'), `${path}.codes`),
    gate: verdict === 'REFUSED' ? strOrNull(opt(d, 'gate') ?? null, `${dp}.gate`) : null,
    reason: verdict === 'REFUSED' ? strOrNull(opt(d, 'reason') ?? null, `${dp}.reason`) : null,
    quality: verdict === 'REFUSED' ? strOrNull(opt(d, 'quality') ?? null, `${dp}.quality`) : null,
    condition: verdict === 'REFUSED' ? strOrNull(opt(d, 'condition') ?? null, `${dp}.condition`) : null,
    sized: verdict === 'PASS' ? sized(d, dp) : null,
    not_previewed:
      verdict === 'NOT_PREVIEWED'
        ? { code: str(has(d, 'code', dp), `${dp}.code`), why: str(has(d, 'why', dp), `${dp}.why`) }
        : null,
    source_decided_at: timeOrNull(opt(d, 'source_decided_at') ?? null, `${dp}.source_decided_at`),
  };
}

export function parseRuntimeGates(raw: unknown): GatesEnvelope {
  return parseEnvelope(raw, GATES_SCHEMA, (value, path) => {
    const o = obj(value, path);
    const pRaw = has(o, 'preview', path);
    const pp = `${path}.preview`;
    const rp = `${path}.read`;
    const r = obj(has(o, 'read', path), rp);
    const rec = has(o, 'recorder', path);
    let preview: GatesPreview | null = null;
    if (pRaw !== null) {
      const p = obj(pRaw, pp);
      const c = obj(has(p, 'counts', pp), `${pp}.counts`);
      preview = {
        baseline_at: timeOrNull(has(p, 'baseline_at', pp), `${pp}.baseline_at`),
        written_at: timeOrNull(has(p, 'written_at', pp), `${pp}.written_at`),
        every_s: numOrNull(opt(p, 'every_s') ?? null, `${pp}.every_s`),
        refresh_s: numOrNull(opt(p, 'refresh_s') ?? null, `${pp}.refresh_s`),
        counts: { by_verdict: counts(opt(c, 'by_verdict'), `${pp}.counts.by_verdict`), by_gate: counts(opt(c, 'by_gate'), `${pp}.counts.by_gate`) },
        items: list(has(p, 'items', pp), `${pp}.items`, parseItem),
      };
    }
    return {
      market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
      preview,
      recorder:
        rec === null
          ? null
          : (() => {
              const ro = obj(rec, `${path}.recorder`);
              const cs = opt(ro, 'counts');
              return {
                at: timeOrNull(has(ro, 'at', `${path}.recorder`), `${path}.recorder.at`),
                counts: cs !== null && typeof cs === 'object' && !Array.isArray(cs) ? (cs as Record<string, unknown>) : null,
              };
            })(),
      read: {
        files: intOrNull(has(r, 'files', rp), `${rp}.files`) ?? 0,
        truncated: intOrNull(has(r, 'truncated', rp), `${rp}.truncated`) ?? 0,
        unreadable: list(has(r, 'unreadable', rp), `${rp}.unreadable`, (v, p) => {
          const u = obj(v, p);
          return { file: str(has(u, 'file', p), `${p}.file`), reason: str(has(u, 'reason', p), `${p}.reason`) };
        }),
      },
      blank_reason: blankReasonRequired(o, path),
    };
  });
}
