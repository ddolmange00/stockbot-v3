/**
 * 플레이북 점수카드(STR-32 §0-2) — 판단 경로 '점수·등급' 줄의 글자. 계약·가드는 data/scoreCard.ts(서버 §15
 * `insert_score_card`: 러너가 자본 결정 링크에 각인한 카드). 등급은 진입 여부가 아니라 위험 단계(얼마나 크게)다 — 화면은 등급을
 * 거절·적격처럼 말하지 않는다. 점수·등급을 다시 계산하지 않는다.
 */
import type { ScoreCard } from '../../data/scoreCard';
import { say } from '../../glossary';

export { INDICATOR_STATUSES, SCORE_GRADES, parseScoreCard, type IndicatorReading, type ScoreCard } from '../../data/scoreCard';

/** 등급의 뜻 한 줄 — 화면 고정 문장(리드 46 지시). */
export const GRADE_MEANING = '등급은 얼마나 크게 거는지(위험 단계)다 — 거절이나 진입 판정이 아니다';

const pct = (x: number | null) => (x === null ? '—' : `${Math.floor(x * 1000) / 10}%`);

/** 판단 경로 한 줄 — 등급 · 위험 단계 · 점수 · 범위(범위 0.5 미만이면 등급 B 고정과 그 코드). 값은 서버 그대로, 백분율 표기만. */
export function scoreLine(c: ScoreCard): string {
  const tier = c.risk_tier === null ? '위험 단계 —' : `위험 단계 ×${c.risk_tier}`;
  const cap = c.capped_by_coverage ? ` · 범위 0.5 미만 — 점수와 무관하게 등급 B 고정${c.cap_reason ? `(${c.cap_reason})` : ''}` : '';
  return `등급 ${c.grade} · ${tier} · 점수 ${pct(c.score)} · 범위 ${pct(c.coverage)}${cap}`;
}

/** 카드의 출처 한 줄 — 표(플레이북) · 국면 표 · 규칙 판, 없으면 서버 사유. */
export function cardBasis(c: ScoreCard): string {
  const table = c.playbook ? say('playbook', c.playbook, c.playbook) : `표 — ${c.playbook_blank_reason ?? '—'}`;
  const regime = c.regime ? `국면 ${c.regime}` : `국면 — ${c.regime_blank_reason ?? '—'}`;
  const rule = c.rule ?? `규칙 판 — ${c.rule_blank_reason ?? '—'}`;
  return `${table} · ${regime} · ${rule}`;
}

/** 지표 행 툴팁 — 상태별(모르는 행은 숨기지 않고 각인된 원인 코드와 수치를 보인다). */
export function indicatorLines(c: ScoreCard): string[] {
  return c.per_indicator.map((r) => {
    const reading =
      r.status === 'KNOWN'
        ? `원값 ${r.raw ?? '—'} → ${pct(r.f)}`
        : r.status === 'STATED'
          ? `상태 ${r.state ?? '—'} → ${pct(r.f)}`
          : `${r.status}${r.cause && r.cause !== r.status ? ` · ${r.cause}${r.cause_number && r.cause_number !== '1' ? `(${r.cause_number})` : ''}` : ''}`;
    return `${r.group ?? '—'} · ${r.id} — ${reading} · 가중 ${pct(r.weight)}`;
  });
}
