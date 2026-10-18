/**
 * 플레이북 점수카드(STR-32 §0-2) — 판단 경로 '점수·등급' 줄의 글자. 계약·가드는 data/scoreCard.ts(서버 §15
 * `insert_score_card`: 러너가 자본 결정 링크에 각인한 카드). 등급은 진입 여부가 아니라 위험 단계(얼마나 크게)다 — 화면은 등급을
 * 거절·적격처럼 말하지 않는다. 점수·등급을 다시 계산하지 않는다.
 *
 * T1.3a(규칙 .9): 카드의 점수는 결합 점수 C — 서버 이름표(`score_label`, 'C(스토리 w · 플레이북)')로 부르고, 그 옆에 P(플레이북
 * 점수) · S(스토리 점수와 그 범위, 범위 0.5 미만이면 C = P) · w 를 서버 각인 그대로 보인다. 모르는 스토리 항목은 원인을 사람 말로
 * (용어집 `storyCause`). C 를 화면에서 다시 계산하지 않는다.
 */
import type { ScoreCard, StoryItem } from '../../data/scoreCard';
import { say } from '../../glossary';

export { INDICATOR_STATUSES, SCORE_GRADES, STORY_ITEM_STATUSES, parseScoreCard, type IndicatorReading, type ScoreCard, type StoryItem } from '../../data/scoreCard';

/** 등급의 뜻 한 줄 — 화면 고정 문장(리드 46 지시). */
export const GRADE_MEANING = '등급은 얼마나 크게 거는지(위험 단계)다 — 거절이나 진입 판정이 아니다';

const pct = (x: number | null) => (x === null ? '—' : `${Math.floor(x * 1000) / 10}%`);

/** 스토리 S 의 한 칸 — S(범위, 0.5 미만이면 C = P) · w, 스토리가 없으면 서버 사유. */
function storyPart(c: ScoreCard): string {
  const s = c.story;
  if (s === null) return `S — ${c.story_blank_reason ?? '—'}`;
  const score = s.score === null ? `S 없음(${s.score_blank_reason ?? '—'})` : `S ${pct(s.score)}`;
  const low = s.coverage_low ? ' · 0.5 미만이라 C = P' : '';
  return `${score}(범위 ${pct(s.coverage)}${low}) · w ${pct(s.w)}`;
}

/**
 * 판단 경로 한 줄 — 등급 · 위험 단계 · 점수(서버 이름표: 결합이면 C, 옛 결정이면 P) · 결합이면 P 와 S(범위) · w · 플레이북 범위
 * (0.5 미만은 기록만 — 규칙 .8: 등급은 점수로 정한다). 값은 서버 그대로, 백분율 표기만.
 */
export function scoreLine(c: ScoreCard): string {
  const tier = c.risk_tier === null ? '위험 단계 —' : `위험 단계 ×${c.risk_tier}`;
  const parts = [`등급 ${c.grade}`, tier, `${c.score_label ?? '점수'} ${pct(c.score)}`];
  const combined = c.score_basis === 'COMBINED';
  if (combined) {
    parts.push(c.playbook_score === null ? `P 없음(${c.playbook_score_blank_reason ?? '—'})` : `P ${pct(c.playbook_score)}`);
    parts.push(storyPart(c));
  }
  const cap = c.capped_by_coverage ? ' — 0.5 미만(기록만, 등급은 점수로)' : '';
  parts.push(`${combined ? 'P 범위' : '범위'} ${pct(c.coverage)}${cap}`);
  return parts.join(' · ');
}

/** 스토리 항목 한 줄 — 아는 항목은 정규화 값, 상태로 아는 항목은 상태의 말, 모르는 항목은 원인의 말(수치가 있으면 함께). */
function storyItemText(r: StoryItem): string {
  const name = say('storyItem', r.id, r.id);
  const weight = r.weight === null ? '' : ` · 가중 ${pct(r.weight)}`;
  if (r.status === 'KNOWN') return `${name} — ${pct(r.f)}${weight}`;
  if (r.status === 'STATED') return `${name} — ${say('storyState', r.state, r.state ?? '—')} → ${pct(r.f)}${weight}`;
  const n = r.cause_number && r.cause_number !== '1' ? `(${r.cause_number})` : '';
  return `${name} — 빠짐: ${say('storyCause', r.cause ?? r.status, r.cause ?? r.status)}${n}${weight}`;
}

/** 스토리 항목 툴팁 줄(서버 `story.per_item[]` 순서) — 스토리가 없으면 빈 목록. */
export function storyLines(c: ScoreCard): string[] {
  return c.story === null ? [] : c.story.per_item.map(storyItemText);
}

/** 모르는 스토리 항목과 그 원인 한 줄 — 모두 알면 null. */
export function storyMissing(c: ScoreCard): string | null {
  const missing = (c.story?.per_item ?? []).filter((r) => r.status !== 'KNOWN' && r.status !== 'STATED');
  if (missing.length === 0) return null;
  return `스토리 모르는 항목 ${missing.length}개 — ${missing.map((r) => `${say('storyItem', r.id, r.id)}(${say('storyCause', r.cause ?? r.status, r.cause ?? r.status)})`).join(' · ')}`;
}

/** 카드의 출처 한 줄 — 표(플레이북) · 국면 표 · 규칙 판, 없으면 서버 사유. */
export function cardBasis(c: ScoreCard): string {
  const table = c.playbook ? say('playbook', c.playbook, c.playbook) : `표 — ${c.playbook_blank_reason ?? '—'}`;
  const regime = c.regime ? `국면 ${c.regime}` : `국면 — ${c.regime_blank_reason ?? '—'}`;
  const rule = c.rule ?? `규칙 판 — ${c.rule_blank_reason ?? '—'}`;
  const s = c.story;
  const story = s === null ? '' : ` · 스토리 맥락 ${say('storyContext', s.context, s.context)} · ${s.rule ?? `스토리 규칙 판 — ${s.rule_blank_reason ?? '—'}`}`;
  return `${table} · ${regime} · ${rule}${story}`;
}

/** 지표 행 툴팁 — 상태별(모르는 행은 숨기지 않고 각인된 원인 코드와 수치를 보인다). */
export function indicatorLines(c: ScoreCard): string[] {
  return c.per_indicator.map((r) => {
    const reading =
      r.status === 'KNOWN'
        ? `원값 ${r.raw ?? '—'} → ${pct(r.f)}`
        : r.status === 'STATED'
          ? `상태 ${r.state ?? '—'} → ${pct(r.f)}`
          : r.status === 'COUNTED_IN_STORY'
            ? `스토리가 셈(${say('storyItem', r.counted_in, r.counted_in ?? '—')}) — P 에서 뺌`
            : `${r.status}${r.cause && r.cause !== r.status ? ` · ${r.cause}${r.cause_number && r.cause_number !== '1' ? `(${r.cause_number})` : ''}` : ''}`;
    return `${r.group ?? '—'} · ${r.id} — ${reading} · 가중 ${pct(r.weight)}`;
  });
}
