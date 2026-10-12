/**
 * 플레이북 점수카드(STR-32 §0-2 · `stock_strategy::playbook::score`, 규칙 `playbook_score.2026-10-13.1`) — 화면 쪽 타입과 가드·글자.
 * 러너가 결정 행에 점수카드를 싣는 자리(numbers 라벨)는 c2 가 연결하면서 정한다(리드 46 2026-10-13) — 그 전까지 판단 경로의
 * '점수·등급' 줄은 계약 공백이다. 필드 이름은 리드가 전한 그대로다.
 * 등급은 진입 여부가 아니라 위험 단계(얼마나 크게)다 — 화면은 등급을 거절·적격처럼 말하지 않는다. 점수·등급을 다시 계산하지 않는다.
 */
import { boolOrNull, has, list, numOrNull, obj, oneOf, opt, str, strOrNull } from '../../data/guard';

export const SCORE_GRADES = ['A', 'B', 'C', 'D'] as const;
export const INDICATOR_STATUSES = ['KNOWN', 'UNKNOWN', 'NOT_SUPPLIED', 'NON_FINITE', 'DUPLICATE'] as const;

/** 등급의 뜻 한 줄 — 화면 고정 문장(리드 46 지시). */
export const GRADE_MEANING = '등급은 얼마나 크게 거는지(위험 단계)다 — 거절이나 진입 판정이 아니다';

export interface IndicatorReading {
  group: string;
  id: string;
  /** 원값 — 모르거나 유한하지 않으면 null. */
  raw: number | null;
  /** 정규화 값 0..1 — KNOWN 일 때만. */
  f: number | null;
  /** 가중치(비율). */
  weight: number | null;
  status: (typeof INDICATOR_STATUSES)[number];
}

export interface ScoreCard {
  rule: string;
  playbook: string;
  per_indicator: IndicatorReading[];
  /** 아는 행만의 가중 평균 0..1 — 아는 행이 없으면 null. */
  score: number | null;
  /** 아는 가중치 ÷ 전체 가중치 0..1. */
  coverage: number | null;
  grade: (typeof SCORE_GRADES)[number];
  /** 범위(coverage)가 낮아 등급이 깎였는가. */
  capped_by_coverage: boolean | null;
  /** 깎인 까닭 코드(예: coverage_low) — 없으면 null. */
  cap_reason: string | null;
  /** 위험 단계 배수(예: 1.25) — 기본 위험에 곱한다(서버). */
  risk_tier: number | null;
}

export function parseScoreCard(value: unknown, path: string): ScoreCard | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  return {
    rule: str(has(o, 'rule', path), `${path}.rule`),
    playbook: str(has(o, 'playbook', path), `${path}.playbook`),
    per_indicator: list(has(o, 'per_indicator', path), `${path}.per_indicator`, (v, p) => {
      const r = obj(v, p);
      return {
        group: str(has(r, 'group', p), `${p}.group`),
        id: str(has(r, 'id', p), `${p}.id`),
        raw: numOrNull(opt(r, 'raw'), `${p}.raw`),
        f: numOrNull(opt(r, 'f'), `${p}.f`),
        weight: numOrNull(opt(r, 'weight'), `${p}.weight`),
        status: oneOf(has(r, 'status', p), `${p}.status`, INDICATOR_STATUSES),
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

const pct = (x: number | null) => (x === null ? '—' : `${Math.floor(x * 1000) / 10}%`);

/** 판단 경로 한 줄 — 등급 · 위험 단계 · 점수 · 범위(깎였으면 그 까닭). 값은 서버 그대로, 백분율 표기만. */
export function scoreLine(c: ScoreCard): string {
  const tier = c.risk_tier === null ? '위험 단계 —' : `위험 단계 ×${c.risk_tier}`;
  const cap = c.capped_by_coverage ? ` · 범위 부족으로 등급 낮춤${c.cap_reason ? `(${c.cap_reason})` : ''}` : '';
  return `등급 ${c.grade} · ${tier} · 점수 ${pct(c.score)} · 범위 ${pct(c.coverage)}${cap}`;
}

/** 지표 행 툴팁 — 상태별(모르는 행은 숨기지 않는다). */
export function indicatorLines(c: ScoreCard): string[] {
  return c.per_indicator.map((r) => `${r.group} · ${r.id} — ${r.status === 'KNOWN' ? `원값 ${r.raw ?? '—'} → ${pct(r.f)}` : r.status} · 가중 ${pct(r.weight)}`);
}
