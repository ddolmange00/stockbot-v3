/**
 * 플레이북 점수카드(STR-32 §0-2 · `stock_strategy::playbook::score`) — 서버 계약(§15, ec 2026-10-13: `runtime/evidence.rs`
 * `insert_score_card`). 러너가 자본 결정 링크에 각인한 값(등급 · 위험 단계 · 점수 · 범위 · 표의 행마다 가중치와 정규화 값 또는
 * 모르는 사유)을 서버가 묶어 `ui.runtime_candidate.v1` 의 `score_card`, `ui.runtime_position.v1` 의 `position.score_card` 로 준다.
 * 비율은 0..1 숫자(각인 ppm ÷ 10⁶). 화면은 점수·등급을 다시 계산하지 않는다.
 *
 * T1.3a(규칙 .9, FLOW-1018 §1-3): `score` 는 결합 점수 C = w·S + (1 − w)·P(스토리가 효력 없으면 C = P) — `score_basis` 가
 * `COMBINED`(스토리 각인 있음) · `PLAYBOOK_ONLY`(스토리 전의 결정, 점수 = P), `score_label` 이 그 이름. P = `playbook_score`,
 * S 와 범위 · w · 항목 = `story`(러너 각인 그대로).
 */
import { boolOrNull, has, list, numOrNull, obj, oneOf, oneOfOrNull, opt, str, strOrNull } from './guard';

export const SCORE_GRADES = ['A', 'B', 'C', 'D'] as const;
/** 행 상태 — KNOWN(정규화 값) · STATED(상태로 앎, 상태 코드) · 그 밖은 모르는 까닭(각인된 원인 코드). */
export const INDICATOR_STATUSES = ['KNOWN', 'STATED', 'UNKNOWN', 'NOT_SUPPLIED', 'NON_FINITE', 'DUPLICATE', 'COUNTED_IN_STORY'] as const;
/** 스토리 항목 상태 — 플레이북 행과 같되 스토리가 세는 행(COUNTED_IN_STORY)은 없다. */
export const STORY_ITEM_STATUSES = ['KNOWN', 'STATED', 'UNKNOWN', 'NOT_SUPPLIED', 'NON_FINITE', 'DUPLICATE'] as const;
/** 점수 근거 — 결합(C) · 플레이북만(P). */
export const SCORE_BASES = ['COMBINED', 'PLAYBOOK_ONLY'] as const;

export interface IndicatorReading {
  /** §0-2 지표 묶음 — 어느 표에도 없는 id 면 null(사유). */
  group: string | null;
  id: string;
  /** 원값 — 러너가 각인한 지표만(52주 고가 근접도), 그 밖은 null(사유). */
  raw: number | null;
  /** 정규화 값 0..1 — KNOWN · STATED 일 때만. */
  f: number | null;
  /** 가중치(비율) — 가중치 각인 전의 결정이면 null(사유). */
  weight: number | null;
  status: (typeof INDICATOR_STATUSES)[number];
  /** STATED 의 상태 코드(예: NO_BAND_ABOVE). */
  state: string | null;
  /** 모르는 행의 원인 코드와 그 수치(분 · 봉 수 …, 원인이 수치를 갖지 않으면 1). */
  cause: string | null;
  cause_number: string | null;
  /** COUNTED_IN_STORY 행을 세는 스토리 항목(예: adverse_clear) — 그 밖은 null. */
  counted_in: string | null;
}

/** 스토리 항목 한 줄(서버 `story.per_item[]`). */
export interface StoryItem {
  id: string;
  f: number | null;
  status: (typeof STORY_ITEM_STATUSES)[number];
  state: string | null;
  cause: string | null;
  cause_number: string | null;
  /** 항목 가중치 — 러너가 각인하지 않으면 null(사유). */
  weight: number | null;
  weight_blank_reason: string | null;
}

/** 스토리 점수 S(서버 `story`) — 맥락 · 규칙 판 · S · 범위 · 낮은 범위(C = P) · w · 항목. */
export interface StoryScore {
  context: string;
  rule: string | null;
  rule_blank_reason: string | null;
  score: number | null;
  score_blank_reason: string | null;
  coverage: number | null;
  /** 범위 0.5 미만(또는 S 없음) — 스토리가 효력 없고 C = P. */
  coverage_low: boolean;
  in_force: boolean;
  /** C = w·S + (1 − w)·P 의 w(서버 각인). */
  w: number | null;
  per_item: StoryItem[];
}

export interface ScoreCard {
  /** 점수 규칙 판 — 러너가 각인하지 않으면 null(사유 = `rule_blank_reason`). */
  rule: string | null;
  rule_blank_reason: string | null;
  /** 점수 표(플레이북 코드, 예: PB_BRK) — 표 각인 전의 결정이면 null(사유). */
  playbook: string | null;
  playbook_blank_reason: string | null;
  link_id: string | null;
  decided_at: string | null;
  /** 점수 국면 표(UPTREND · RANGE · DOWNTREND · HIGH_VOL) — 못 골랐으면 null(사유: 원인 코드와 수치). */
  regime: string | null;
  regime_blank_reason: string | null;
  per_indicator: IndicatorReading[];
  /** 카드의 점수 0..1 — 결합 점수 C(규칙 .9), 스토리 전의 결정이면 P. 없으면 null(등급 D). */
  score: number | null;
  /** 점수가 무엇인가 — COMBINED(C) · PLAYBOOK_ONLY(P). 옛 서버면 null. */
  score_basis: (typeof SCORE_BASES)[number] | null;
  /** 점수의 사람 말 이름(서버, 예: 'C(스토리 w · 플레이북)'). */
  score_label: string | null;
  /** 플레이북 점수 P 0..1 — 없으면 null(사유). */
  playbook_score: number | null;
  playbook_score_blank_reason: string | null;
  /** 스토리 점수 S — 스토리 전의 결정이면 null(사유). */
  story: StoryScore | null;
  story_blank_reason: string | null;
  /** 플레이북 표의 아는 가중치 ÷ 전체 가중치 0..1(P 의 범위). */
  coverage: number | null;
  grade: (typeof SCORE_GRADES)[number];
  /** 범위 0.5 미만 — 점수와 무관하게 등급 B(기본 위험)로 고정했는가. */
  capped_by_coverage: boolean | null;
  /** 고정한 까닭 코드(COVERAGE_LOW) — 없으면 null. */
  cap_reason: string | null;
  /** 위험 단계 배수(예: 1.25) — 기본 위험에 곱한다(서버). */
  risk_tier: number | null;
}

function parseStory(value: unknown, path: string): StoryScore | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  return {
    context: str(has(o, 'context', path), `${path}.context`),
    rule: strOrNull(opt(o, 'rule'), `${path}.rule`),
    rule_blank_reason: strOrNull(opt(o, 'rule_blank_reason'), `${path}.rule_blank_reason`),
    score: numOrNull(opt(o, 'score'), `${path}.score`),
    score_blank_reason: strOrNull(opt(o, 'score_blank_reason'), `${path}.score_blank_reason`),
    coverage: numOrNull(opt(o, 'coverage'), `${path}.coverage`),
    coverage_low: boolOrNull(has(o, 'coverage_low', path), `${path}.coverage_low`) === true,
    in_force: boolOrNull(has(o, 'in_force', path), `${path}.in_force`) === true,
    w: numOrNull(opt(o, 'w'), `${path}.w`),
    per_item: list(has(o, 'per_item', path), `${path}.per_item`, (v, p) => {
      const r = obj(v, p);
      return {
        id: str(has(r, 'id', p), `${p}.id`),
        f: numOrNull(opt(r, 'f'), `${p}.f`),
        status: oneOf(has(r, 'status', p), `${p}.status`, STORY_ITEM_STATUSES),
        state: strOrNull(opt(r, 'state'), `${p}.state`),
        cause: strOrNull(opt(r, 'cause'), `${p}.cause`),
        cause_number: strOrNull(opt(r, 'cause_number'), `${p}.cause_number`),
        weight: numOrNull(opt(r, 'weight'), `${p}.weight`),
        weight_blank_reason: strOrNull(opt(r, 'weight_blank_reason'), `${p}.weight_blank_reason`),
      };
    }),
  };
}

export function parseScoreCard(value: unknown, path: string): ScoreCard | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  return {
    rule: strOrNull(opt(o, 'rule'), `${path}.rule`),
    rule_blank_reason: strOrNull(opt(o, 'rule_blank_reason'), `${path}.rule_blank_reason`),
    playbook: strOrNull(opt(o, 'playbook'), `${path}.playbook`),
    playbook_blank_reason: strOrNull(opt(o, 'playbook_blank_reason'), `${path}.playbook_blank_reason`),
    link_id: strOrNull(opt(o, 'link_id'), `${path}.link_id`),
    decided_at: strOrNull(opt(o, 'decided_at'), `${path}.decided_at`),
    regime: strOrNull(opt(o, 'regime'), `${path}.regime`),
    regime_blank_reason: strOrNull(opt(o, 'regime_blank_reason'), `${path}.regime_blank_reason`),
    per_indicator: list(has(o, 'per_indicator', path), `${path}.per_indicator`, (v, p) => {
      const r = obj(v, p);
      return {
        group: strOrNull(opt(r, 'group'), `${p}.group`),
        id: str(has(r, 'id', p), `${p}.id`),
        raw: numOrNull(opt(r, 'raw'), `${p}.raw`),
        f: numOrNull(opt(r, 'f'), `${p}.f`),
        weight: numOrNull(opt(r, 'weight'), `${p}.weight`),
        status: oneOf(has(r, 'status', p), `${p}.status`, INDICATOR_STATUSES),
        state: strOrNull(opt(r, 'state'), `${p}.state`),
        cause: strOrNull(opt(r, 'cause'), `${p}.cause`),
        cause_number: strOrNull(opt(r, 'cause_number'), `${p}.cause_number`),
        counted_in: strOrNull(opt(r, 'counted_in'), `${p}.counted_in`),
      };
    }),
    score: numOrNull(opt(o, 'score'), `${path}.score`),
    score_basis: oneOfOrNull(opt(o, 'score_basis'), `${path}.score_basis`, SCORE_BASES),
    score_label: strOrNull(opt(o, 'score_label'), `${path}.score_label`),
    playbook_score: numOrNull(opt(o, 'playbook_score'), `${path}.playbook_score`),
    playbook_score_blank_reason: strOrNull(opt(o, 'playbook_score_blank_reason'), `${path}.playbook_score_blank_reason`),
    story: parseStory(opt(o, 'story'), `${path}.story`),
    story_blank_reason: strOrNull(opt(o, 'story_blank_reason'), `${path}.story_blank_reason`),
    coverage: numOrNull(opt(o, 'coverage'), `${path}.coverage`),
    grade: oneOf(has(o, 'grade', path), `${path}.grade`, SCORE_GRADES),
    capped_by_coverage: boolOrNull(opt(o, 'capped_by_coverage'), `${path}.capped_by_coverage`),
    cap_reason: strOrNull(opt(o, 'cap_reason'), `${path}.cap_reason`),
    risk_tier: numOrNull(opt(o, 'risk_tier'), `${path}.risk_tier`),
  };
}
