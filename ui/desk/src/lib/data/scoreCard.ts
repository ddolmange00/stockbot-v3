/**
 * 플레이북 점수카드(STR-32 §0-2 · `stock_strategy::playbook::score`) — 서버 계약(§15, ec 2026-10-13: `runtime/evidence.rs`
 * `insert_score_card`). 러너가 자본 결정 링크에 각인한 값(등급 · 위험 단계 · 점수 · 범위 · 표의 행마다 가중치와 정규화 값 또는
 * 모르는 사유)을 서버가 묶어 `ui.runtime_candidate.v1` 의 `score_card`, `ui.runtime_position.v1` 의 `position.score_card` 로 준다.
 * 비율은 0..1 숫자(각인 ppm ÷ 10⁶). 화면은 점수·등급을 다시 계산하지 않는다.
 */
import { boolOrNull, has, list, numOrNull, obj, oneOf, opt, str, strOrNull } from './guard';

export const SCORE_GRADES = ['A', 'B', 'C', 'D'] as const;
/** 행 상태 — KNOWN(정규화 값) · STATED(상태로 앎, 상태 코드) · 그 밖은 모르는 까닭(각인된 원인 코드). */
export const INDICATOR_STATUSES = ['KNOWN', 'STATED', 'UNKNOWN', 'NOT_SUPPLIED', 'NON_FINITE', 'DUPLICATE'] as const;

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
  /** 아는 행만의 가중 평균 0..1 — 아는 행이 없으면 null(등급 D). */
  score: number | null;
  /** 아는 가중치 ÷ 전체 가중치 0..1. */
  coverage: number | null;
  grade: (typeof SCORE_GRADES)[number];
  /** 범위 0.5 미만 — 점수와 무관하게 등급 B(기본 위험)로 고정했는가. */
  capped_by_coverage: boolean | null;
  /** 고정한 까닭 코드(COVERAGE_LOW) — 없으면 null. */
  cap_reason: string | null;
  /** 위험 단계 배수(예: 1.25) — 기본 위험에 곱한다(서버). */
  risk_tier: number | null;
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
      };
    }),
    score: numOrNull(opt(o, 'score'), `${path}.score`),
    coverage: numOrNull(opt(o, 'coverage'), `${path}.coverage`),
    grade: oneOf(has(o, 'grade', path), `${path}.grade`, SCORE_GRADES),
    capped_by_coverage: boolOrNull(opt(o, 'capped_by_coverage'), `${path}.capped_by_coverage`),
    cap_reason: strOrNull(opt(o, 'cap_reason'), `${path}.cap_reason`),
    risk_tier: numOrNull(opt(o, 'risk_tier'), `${path}.risk_tier`),
  };
}
