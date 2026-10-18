/** 플레이북 점수카드 가드·글자(STR-32 §0-2) — 값은 서버 그대로, 모르는 지표는 숨기지 않음, 등급은 거절이 아니라는 문장. */
import { describe, expect, it } from 'vitest';
import { ContractError } from '../../data/guard';
import { say } from '../../glossary';
import { GRADE_MEANING, cardBasis, indicatorLines, parseScoreCard, scoreLine, storyLines, storyMissing } from './scoreCard';

const sample = {
  rule: 'playbook_score.2026-10-13.1',
  playbook: 'PB_BRK',
  per_indicator: [
    { group: 'volume', id: 'rvol_tod', raw: 2.4, f: 0.8, weight: 0.2, status: 'KNOWN' },
    { group: 'structure', id: 'base_contractions', raw: null, f: null, weight: 0.15, status: 'NOT_SUPPLIED' },
  ],
  score: 0.8,
  coverage: 0.42,
  grade: 'B',
  capped_by_coverage: true,
  cap_reason: 'COVERAGE_LOW',
  risk_tier: 1,
};

describe('점수카드', () => {
  it('리드가 전한 필드 그대로 읽는다 · 없으면 null', () => {
    const c = parseScoreCard(sample, 'sc')!;
    expect(c).toMatchObject({ playbook: 'PB_BRK', grade: 'B', capped_by_coverage: true, cap_reason: 'COVERAGE_LOW', risk_tier: 1 });
    expect(c.per_indicator[1].status).toBe('NOT_SUPPLIED');
    expect(parseScoreCard(null, 'sc')).toBeNull();
  });

  it('닫힌 집합 밖 등급·상태는 계약 위반', () => {
    expect(() => parseScoreCard({ ...sample, grade: 'E' }, 'sc')).toThrow(ContractError);
    expect(() => parseScoreCard({ ...sample, per_indicator: [{ ...sample.per_indicator[0], status: 'MAYBE' }] }, 'sc')).toThrow(ContractError);
  });

  it('한 줄 = 등급 · 위험 단계 · 점수 · 범위(깎인 까닭), 모르는 지표도 줄에 남는다', () => {
    const c = parseScoreCard(sample, 'sc')!;
    // 옛 서버(점수 근거 칸 없음): 점수의 이름표 없이 '점수', 범위 0.5 미만은 기록만(규칙 .8 — 등급은 점수로).
    expect(scoreLine(c)).toBe('등급 B · 위험 단계 ×1 · 점수 80% · 범위 42% — 0.5 미만(기록만, 등급은 점수로)');
    expect(indicatorLines(c)).toEqual(['volume · rvol_tod — 원값 2.4 → 80% · 가중 20%', 'structure · base_contractions — NOT_SUPPLIED · 가중 15%']);
  });

  it('서버 모양(§15) — 규칙·표·국면이 없으면 사유, 상태로 아는 행과 각인된 원인', () => {
    const c = parseScoreCard(
      {
        ...sample,
        rule: null,
        rule_blank_reason: '러너가 결정 링크에 점수 규칙 판을 각인하지 않음',
        regime: null,
        regime_blank_reason: '국면 표를 고르지 못해 기본 표로 점수 — 사유 BENCHMARK_SHORT(40)',
        link_id: 'CAPITAL_DECISION:capital:c-1@50',
        decided_at: null,
        per_indicator: [
          { group: 'structure', id: 'next_resistance_r', raw: null, f: 1, weight: 0.1, status: 'STATED', state: 'NO_BAND_ABOVE', cause: null, cause_number: null },
          { group: 'flow', id: 'sector_rs_strength', raw: null, f: null, weight: 0.1, status: 'UNKNOWN', state: null, cause: 'SECTOR_SHORT', cause_number: '40' },
        ],
      },
      'sc',
    )!;
    expect(cardBasis(c)).toBe(`${say('playbook', 'PB_BRK')} · 국면 — 국면 표를 고르지 못해 기본 표로 점수 — 사유 BENCHMARK_SHORT(40) · 규칙 판 — 러너가 결정 링크에 점수 규칙 판을 각인하지 않음`);
    expect(indicatorLines(c)).toEqual(['structure · next_resistance_r — 상태 NO_BAND_ABOVE → 100% · 가중 10%', 'flow · sector_rs_strength — UNKNOWN · SECTOR_SHORT(40) · 가중 10%']);
  });

  // T1.3a(규칙 .9): 서버 `insert_score_card` 의 결합 카드 — C 는 서버 값 그대로 이름표와 함께, P · S(범위) · w 도 각인 그대로.
  const combined = {
    ...sample,
    score: 0.62,
    coverage: 0.5,
    capped_by_coverage: false,
    cap_reason: null,
    score_basis: 'COMBINED',
    score_label: 'C(스토리 w · 플레이북)',
    playbook_score: 0.6,
    story: {
      context: 'PULLBACK',
      rule: 'story.2026-10-18.1',
      score: 0.666666,
      coverage: 0.65,
      coverage_low: false,
      in_force: true,
      w: 0.3,
      per_item: [
        { id: 'earn_growth', f: 0.8, status: 'KNOWN', state: null, cause: null, cause_number: null, weight: null },
        { id: 'theme_lead', f: 0, status: 'STATED', state: 'NOT_IN_THEME', cause: null, cause_number: null, weight: null },
        { id: 'earn_surprise', f: null, status: 'UNKNOWN', state: null, cause: 'NO_CONSENSUS_SOURCE', cause_number: '1', weight: null },
        { id: 'quality', f: null, status: 'NOT_SUPPLIED', state: null, cause: 'NO_PRODUCER', cause_number: '1', weight: null },
      ],
    },
    per_indicator: [
      { group: 'volume', id: 'rvol_tod', raw: null, f: 0.6, weight: 0.5, status: 'KNOWN' },
      { group: 'context', id: 'no_news_window', raw: null, f: null, weight: 0.5, status: 'COUNTED_IN_STORY', counted_in: 'adverse_clear' },
    ],
  };

  it('결합 점수 = 서버 C 그대로, 이름표 · P · S(범위) · w 를 각인 그대로 — 화면은 C 를 계산하지 않는다', () => {
    const c = parseScoreCard(combined, 'sc')!;
    expect(scoreLine(c)).toBe('등급 B · 위험 단계 ×1 · C(스토리 w · 플레이북) 62% · P 60% · S 66.6%(범위 65%) · w 30% · P 범위 50%');
    // C 를 0.3 × 0.67 + 0.7 × 0.6 으로 다시 내지 않는다: 서버 값을 바꾸면 줄도 그 값.
    expect(scoreLine({ ...c, score: 0.5 })).toContain('C(스토리 w · 플레이북) 50%');
    expect(cardBasis(c)).toContain(`스토리 맥락 ${say('storyContext', 'PULLBACK')} · story.2026-10-18.1`);
    expect(indicatorLines(c)[1]).toBe(`context · no_news_window — 스토리가 셈(${say('storyItem', 'adverse_clear')}) — P 에서 뺌 · 가중 50%`);
  });

  it('스토리 범위 0.5 미만 = C = P 라고 말한다 · 스토리 전의 결정은 사유', () => {
    const c = parseScoreCard({ ...combined, story: { ...combined.story, coverage: 0.3, coverage_low: true, in_force: false } }, 'sc')!;
    expect(scoreLine(c)).toContain('S 66.6%(범위 30% · 0.5 미만이라 C = P)');
    const old = parseScoreCard({ ...sample, score_basis: 'PLAYBOOK_ONLY', score_label: 'P(플레이북)', story: null, story_blank_reason: '스토리 점수 전의 결정' }, 'sc')!;
    expect(scoreLine(old)).toContain('P(플레이북) 80%');
    expect(scoreLine(old)).not.toContain(' S ');
    expect(storyLines(old)).toEqual([]);
    expect(storyMissing(old)).toBeNull();
  });

  it('모르는 스토리 항목은 원인을 사람 말로, 원 코드를 글자로 쓰지 않는다', () => {
    const c = parseScoreCard(combined, 'sc')!;
    const missing = storyMissing(c)!;
    expect(missing).toContain(`${say('storyItem', 'earn_surprise')}(${say('storyCause', 'NO_CONSENSUS_SOURCE')})`);
    expect(missing).toContain(say('storyCause', 'NO_PRODUCER'));
    expect(missing).not.toMatch(/NO_CONSENSUS_SOURCE|NO_PRODUCER|earn_surprise/);
    const lines = storyLines(c);
    expect(lines[0]).toBe(`${say('storyItem', 'earn_growth')} — 80%`);
    expect(lines[1]).toBe(`${say('storyItem', 'theme_lead')} — ${say('storyState', 'NOT_IN_THEME')} → 0%`);
    for (const line of lines) expect(line).not.toMatch(/[A-Z]{2,}_[A-Z0-9_]+/);
  });

  it('닫힌 집합 밖 점수 근거 · 항목 상태는 계약 위반', () => {
    expect(() => parseScoreCard({ ...combined, score_basis: 'MIXED' }, 'sc')).toThrow(ContractError);
    expect(() => parseScoreCard({ ...combined, story: { ...combined.story, per_item: [{ ...combined.story.per_item[0], status: 'COUNTED_IN_STORY' }] } }, 'sc')).toThrow(ContractError);
  });

  it('등급의 뜻 문장 — 거절이 아니다', () => {
    expect(GRADE_MEANING).toContain('거절이나 진입 판정이 아니다');
  });
});
