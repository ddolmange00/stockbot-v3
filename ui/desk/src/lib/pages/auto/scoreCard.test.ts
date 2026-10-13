/** 플레이북 점수카드 가드·글자(STR-32 §0-2) — 값은 서버 그대로, 모르는 지표는 숨기지 않음, 등급은 거절이 아니라는 문장. */
import { describe, expect, it } from 'vitest';
import { ContractError } from '../../data/guard';
import { say } from '../../glossary';
import { GRADE_MEANING, cardBasis, indicatorLines, parseScoreCard, scoreLine } from './scoreCard';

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
    expect(scoreLine(c)).toBe('등급 B · 위험 단계 ×1 · 점수 80% · 범위 42% · 범위 0.5 미만 — 점수와 무관하게 등급 B 고정(COVERAGE_LOW)');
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

  it('등급의 뜻 문장 — 거절이 아니다', () => {
    expect(GRADE_MEANING).toContain('거절이나 진입 판정이 아니다');
  });
});
