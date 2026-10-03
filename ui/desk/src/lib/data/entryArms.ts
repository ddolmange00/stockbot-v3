/**
 * plan/UI.md §18 `ui.runtime_review.v1.entry_arms` — U5 진입 반사실 갈래(즉시 진입 · 현행 규칙 · 스타터만) 요약의 타입과 런타임 가드.
 *
 * 값·판정·문장은 전부 서버(`entry_arms_summary.v1`, 커널 `composition::counterfactual::summarize`)가 만든다.
 * 화면은 옮기고 그리기만 한다: 비교 문장(`comparisons[].text`)·판정 문장(`verdict.text`)은 그대로, R 은 bp 정수 그대로.
 * 비율(%)은 서버 문장 안에서만 N·유효 N·95% CI 와 함께 나온다 — 화면이 비율을 따로 계산하거나 떼어 보이지 않는다.
 */
import { has, lenientList, list, looseId, nullableObj, num, numOrNull, obj, oneOf, str, strOrNull, timeOrNull, type Obj, type RowDefect } from './guard';
import { signedIntOrNull } from './valuation';

export const ARM_KINDS = ['IMMEDIATE', 'ACTIVE_RULE', 'STARTER_ONLY'] as const;
export type ArmKind = (typeof ARM_KINDS)[number];
const ARM_STATUSES = ['CLOSED', 'NOT_ENTERED', 'CENSORED'] as const;
const VERDICT_STATUSES = ['FIRED', 'NOT_FIRED', 'INSUFFICIENT_SAMPLE'] as const;
const SEVERITIES = ['WARN', 'INFO'] as const;
const SAMPLE_STATUSES = ['NO_ESTIMATE', 'LOW_SAMPLE', 'OK'] as const;

export interface ArmDistribution {
  n: number;
  sum_bp: number | null;
  mean_bp: number | null;
  p25_bp: number | null;
  median_bp: number | null;
  p75_bp: number | null;
  min_bp: number | null;
  max_bp: number | null;
}

export interface ArmBlock {
  arm: ArmKind;
  rows: number;
  closed: number;
  not_entered: number;
  censored: number;
  wins: number;
  losses: number;
  win_r_sum_bp: number;
  loss_r_sum_bp: number;
  /** 비용 후 R(청산 = 순 R, 미진입 = 0) 분포 — 표본 0 이면 null. */
  r_net: ArmDistribution | null;
  by_entry_basis: Record<string, number>;
  by_reason: Record<string, number>;
}

export interface ArmComparison {
  pair: string;
  a: ArmKind;
  b: ArmKind;
  paired: number;
  censored_excluded: number;
  a_better: number;
  b_better: number;
  ties: number;
  a_better_r_sum_bp: number;
  b_better_r_sum_bp: number;
  net_r_sum_bp: number;
  rate: {
    n: number;
    hits: number;
    n_eff: number | null;
    clusters: number;
    rate: number | null;
    ci_lo: number | null;
    ci_hi: number | null;
    status: (typeof SAMPLE_STATUSES)[number];
  };
  verdict: { code: string; status: (typeof VERDICT_STATUSES)[number]; severity: (typeof SEVERITIES)[number]; n_eff: number | null; required: number; text: string };
  /** 서버 문장(짝 N · 유효 N · 비율은 95% CI 와 함께만 · R 합). */
  text: string;
}

export interface ArmGroup {
  key: string;
  market: string;
  market_word: string;
  strategy_id: string | null;
  discovery_axis: string | null;
  package_versions: string[];
  candidates: number;
  arms: ArmBlock[];
  comparisons: ArmComparison[];
}

export interface ArmCell {
  status: (typeof ARM_STATUSES)[number];
  reason: string;
  entry_basis: string;
  r_net_bp: number | null;
  r_gross_bp: number | null;
  mfe_r_bp: number | null;
  mae_r_bp: number | null;
  sessions: number | null;
  entry_date: string | null;
  last_date: string | null;
  package_version: string;
}

export interface ArmRecent {
  candidate_id: string;
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  strategy_id: string | null;
  decided_at: string | null;
  immediate: ArmCell | null;
  active_rule: ArmCell | null;
  starter_only: ArmCell | null;
  blank_reason: string | null;
}

export interface EntryArmsBlock {
  rule: string;
  generator: string;
  fill_rule: string;
  pm_rule: string;
  precision_tier: string;
  basis: string;
  rows: number;
  candidates: number;
  window_days: number;
  from_date: string | null;
  to_date: string | null;
  totals: ArmGroup[];
  groups: ArmGroup[];
  recent: ArmRecent[];
  blank_reason: string | null;
}

function counts(value: unknown, path: string): Record<string, number> {
  const o = obj(value, path);
  const out: Record<string, number> = {};
  for (const [k, v] of Object.entries(o)) out[k] = num(v, `${path}.${k}`);
  return out;
}

function parseDistribution(o: Obj, p: string): ArmDistribution {
  const i = (k: string) => signedIntOrNull(has(o, k, p), `${p}.${k}`);
  return {
    n: num(has(o, 'n', p), `${p}.n`),
    sum_bp: i('sum_bp'),
    mean_bp: i('mean_bp'),
    p25_bp: i('p25_bp'),
    median_bp: i('median_bp'),
    p75_bp: i('p75_bp'),
    min_bp: i('min_bp'),
    max_bp: i('max_bp'),
  };
}

function parseArmBlock(value: unknown, p: string): ArmBlock {
  const o = obj(value, p);
  const int = (k: string) => {
    const v = signedIntOrNull(has(o, k, p), `${p}.${k}`);
    return v ?? 0;
  };
  return {
    arm: oneOf(has(o, 'arm', p), `${p}.arm`, ARM_KINDS),
    rows: num(has(o, 'rows', p), `${p}.rows`),
    closed: num(has(o, 'closed', p), `${p}.closed`),
    not_entered: num(has(o, 'not_entered', p), `${p}.not_entered`),
    censored: num(has(o, 'censored', p), `${p}.censored`),
    wins: num(has(o, 'wins', p), `${p}.wins`),
    losses: num(has(o, 'losses', p), `${p}.losses`),
    win_r_sum_bp: int('win_r_sum_bp'),
    loss_r_sum_bp: int('loss_r_sum_bp'),
    r_net: nullableObj(has(o, 'r_net', p), `${p}.r_net`, parseDistribution),
    by_entry_basis: counts(has(o, 'by_entry_basis', p), `${p}.by_entry_basis`),
    by_reason: counts(has(o, 'by_reason', p), `${p}.by_reason`),
  };
}

function parseComparison(value: unknown, p: string): ArmComparison {
  const o = obj(value, p);
  const r = obj(has(o, 'rate', p), `${p}.rate`);
  const rp = `${p}.rate`;
  const v = obj(has(o, 'verdict', p), `${p}.verdict`);
  const vp = `${p}.verdict`;
  const int = (k: string) => signedIntOrNull(has(o, k, p), `${p}.${k}`) ?? 0;
  return {
    pair: str(has(o, 'pair', p), `${p}.pair`),
    a: oneOf(has(o, 'a', p), `${p}.a`, ARM_KINDS),
    b: oneOf(has(o, 'b', p), `${p}.b`, ARM_KINDS),
    paired: num(has(o, 'paired', p), `${p}.paired`),
    censored_excluded: num(has(o, 'censored_excluded', p), `${p}.censored_excluded`),
    a_better: num(has(o, 'a_better', p), `${p}.a_better`),
    b_better: num(has(o, 'b_better', p), `${p}.b_better`),
    ties: num(has(o, 'ties', p), `${p}.ties`),
    a_better_r_sum_bp: int('a_better_r_sum_bp'),
    b_better_r_sum_bp: int('b_better_r_sum_bp'),
    net_r_sum_bp: int('net_r_sum_bp'),
    rate: {
      n: num(has(r, 'n', rp), `${rp}.n`),
      hits: num(has(r, 'hits', rp), `${rp}.hits`),
      n_eff: numOrNull(has(r, 'n_eff', rp), `${rp}.n_eff`),
      clusters: num(has(r, 'clusters', rp), `${rp}.clusters`),
      rate: numOrNull(has(r, 'rate', rp), `${rp}.rate`),
      ci_lo: numOrNull(has(r, 'ci_lo', rp), `${rp}.ci_lo`),
      ci_hi: numOrNull(has(r, 'ci_hi', rp), `${rp}.ci_hi`),
      status: oneOf(has(r, 'status', rp), `${rp}.status`, SAMPLE_STATUSES),
    },
    verdict: {
      code: str(has(v, 'code', vp), `${vp}.code`),
      status: oneOf(has(v, 'status', vp), `${vp}.status`, VERDICT_STATUSES),
      severity: oneOf(has(v, 'severity', vp), `${vp}.severity`, SEVERITIES),
      n_eff: numOrNull(has(v, 'n_eff', vp), `${vp}.n_eff`),
      required: num(has(v, 'required', vp), `${vp}.required`),
      text: str(has(v, 'text', vp), `${vp}.text`),
    },
    text: str(has(o, 'text', p), `${p}.text`),
  };
}

function parseGroup(value: unknown, p: string): ArmGroup {
  const o = obj(value, p);
  return {
    key: str(has(o, 'key', p), `${p}.key`),
    market: str(has(o, 'market', p), `${p}.market`),
    market_word: str(has(o, 'market_word', p), `${p}.market_word`),
    strategy_id: strOrNull(has(o, 'strategy_id', p), `${p}.strategy_id`),
    discovery_axis: strOrNull(has(o, 'discovery_axis', p), `${p}.discovery_axis`),
    package_versions: list(has(o, 'package_versions', p), `${p}.package_versions`, str),
    candidates: num(has(o, 'candidates', p), `${p}.candidates`),
    arms: list(has(o, 'arms', p), `${p}.arms`, parseArmBlock),
    comparisons: list(has(o, 'comparisons', p), `${p}.comparisons`, parseComparison),
  };
}

function parseCell(o: Obj, p: string): ArmCell {
  const i = (k: string) => signedIntOrNull(has(o, k, p), `${p}.${k}`);
  return {
    status: oneOf(has(o, 'status', p), `${p}.status`, ARM_STATUSES),
    reason: str(has(o, 'reason', p), `${p}.reason`),
    entry_basis: str(has(o, 'entry_basis', p), `${p}.entry_basis`),
    r_net_bp: i('r_net_bp'),
    r_gross_bp: i('r_gross_bp'),
    mfe_r_bp: i('mfe_r_bp'),
    mae_r_bp: i('mae_r_bp'),
    sessions: numOrNull(has(o, 'sessions', p), `${p}.sessions`),
    entry_date: strOrNull(has(o, 'entry_date', p), `${p}.entry_date`),
    last_date: strOrNull(has(o, 'last_date', p), `${p}.last_date`),
    package_version: str(has(o, 'package_version', p), `${p}.package_version`),
  };
}

function parseRecent(value: unknown, p: string): ArmRecent {
  const o = obj(value, p);
  return {
    candidate_id: str(has(o, 'candidate_id', p), `${p}.candidate_id`),
    instrument_id: str(has(o, 'instrument_id', p), `${p}.instrument_id`),
    symbol: strOrNull(has(o, 'symbol', p), `${p}.symbol`),
    name: strOrNull(has(o, 'name', p), `${p}.name`),
    strategy_id: strOrNull(has(o, 'strategy_id', p), `${p}.strategy_id`),
    decided_at: timeOrNull(has(o, 'decided_at', p), `${p}.decided_at`),
    immediate: nullableObj(has(o, 'immediate', p), `${p}.immediate`, parseCell),
    active_rule: nullableObj(has(o, 'active_rule', p), `${p}.active_rule`, parseCell),
    starter_only: nullableObj(has(o, 'starter_only', p), `${p}.starter_only`, parseCell),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
  };
}

/** `entry_arms` 블록 — 없으면(옛 서버·배포 없음) null. 최근 행 하나가 깨지면 그 행만 결함으로 뺀다. */
export function parseEntryArms(value: unknown, path: string, defects: RowDefect[]): EntryArmsBlock | null {
  return nullableObj(value === undefined ? null : value, path, (o, p) => ({
    rule: str(has(o, 'rule', p), `${p}.rule`),
    generator: str(has(o, 'generator', p), `${p}.generator`),
    fill_rule: str(has(o, 'fill_rule', p), `${p}.fill_rule`),
    pm_rule: str(has(o, 'pm_rule', p), `${p}.pm_rule`),
    precision_tier: str(has(o, 'precision_tier', p), `${p}.precision_tier`),
    basis: str(has(o, 'basis', p), `${p}.basis`),
    rows: num(has(o, 'rows', p), `${p}.rows`),
    candidates: num(has(o, 'candidates', p), `${p}.candidates`),
    window_days: num(has(o, 'window_days', p), `${p}.window_days`),
    from_date: strOrNull(has(o, 'from_date', p), `${p}.from_date`),
    to_date: strOrNull(has(o, 'to_date', p), `${p}.to_date`),
    totals: list(has(o, 'totals', p), `${p}.totals`, parseGroup),
    groups: list(has(o, 'groups', p), `${p}.groups`, parseGroup),
    recent: lenientList(has(o, 'recent', p), `${p}.recent`, parseRecent, defects, looseId('candidate_id')),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
  }));
}

/** 갈래 이름(화면 글자 — 값 아님). */
export const ARM_LABEL: Readonly<Record<ArmKind, string>> = {
  IMMEDIATE: '즉시 진입',
  ACTIVE_RULE: '현행 규칙',
  STARTER_ONLY: '스타터만',
};
