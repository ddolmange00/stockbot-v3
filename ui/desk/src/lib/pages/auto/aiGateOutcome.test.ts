/** 자동매매 › 수익 'AI 관문 성과' 화면 말 — 서버 값을 글자로만 옮긴다(부호 · 단위 · 사유), 새 평균 · 비율 없음. */
import { describe, expect, it } from 'vitest';
import type { AiMeasureData } from '../../data/aiGateOutcome';
import { parseRuntimeDetail } from '../../data/runtime';
import { fixtureRuntime } from '../../fixtures/index';
import { contrastCell, counterfactualHead, counterfactualLines, demotedLine, exclusionsLine, headLine, horizonOf, horizonOptions, measureLines, ratePct, rText, signedPct } from './aiGateOutcome';

const data = (market: 'KR' | 'US' = 'KR') => parseRuntimeDetail('aiMeasure', structuredClone(fixtureRuntime('a', { kind: 'aiMeasure', market }))).data as AiMeasureData;

describe('글자', () => {
  it('부호 · 단위 · 빈 값', () => {
    expect(signedPct(1.844)).toBe('+1.84%');
    expect(signedPct(-0.5)).toBe('−0.50%');
    expect(signedPct(0)).toBe('0.00%');
    expect(signedPct(null)).toBeNull();
    expect(signedPct(2.04, '%p')).toBe('+2.04%p');
    expect(ratePct(0.3103)).toBe('31%');
    expect(rText(-0.33)).toBe('−0.33R');
  });
});

describe('AI 관문 성과 표', () => {
  it('기간 고르기 = 서버가 잰 기간, 표 = 측정 × 최종 후보 · 관심 · 제외', () => {
    const d = data();
    expect(horizonOptions(d)).toEqual([
      { id: '3', label: '3세션' },
      { id: '5', label: '5세션' },
      { id: '10', label: '10세션' },
    ]);
    const h = horizonOf(d, 3);
    expect(h?.horizon).toBe(3);
    const lines = measureLines(h!);
    const at = (key: string) => lines.find((l) => l.key === key)!.cells;
    expect(at('n').map((c) => c.text)).toEqual(['41건 · 8세션', '63건 · 8세션', '86건 · 8세션']);
    expect(at('excess_mean').map((c) => c.text)).toEqual(['+1.84%', '+0.37%', '−0.52%']);
    expect(at('excess_mean').map((c) => c.tone)).toEqual(['up', 'up', 'down']);
    // 손절률 = 서버 비율 그대로, 진입한 수를 함께.
    expect(at('stop_rate')[0].text).toBe('31% (29건 중)');
    expect(at('cost_mean')[0]).toEqual({ text: '0.31%', why: null, tone: null });
    expect(contrastCell(h!).text).toBe('+2.04%p');
    expect(counterfactualHead(h!)).toBe('17건 · 6세션 · 표본 적음');
    const cf = counterfactualLines(h!);
    expect(cf.find((l) => l.key === 'stop_rate')!.cells.map((c) => c.text)).toEqual(['46% (13건 중)', '25% (12건 중)']);
  });

  it('아직 끝나지 않은 기간 — 표본 칸 · 값 칸이 비고 사유가 붙는다', () => {
    const h = horizonOf(data(), 10)!;
    const lines = measureLines(h);
    const n = lines.find((l) => l.key === 'n')!.cells[0];
    expect(n.text).toBeNull();
    expect(n.why).toBe('창 진행 중 41');
    const ex = lines.find((l) => l.key === 'excess_mean')!.cells[0];
    expect(ex.text).toBeNull();
    expect(ex.why).toBe('10세션 창이 아직 끝나지 않음 — 기다리는 관측 41건');
    expect(contrastCell(h).why).toContain('양쪽에');
    expect(counterfactualHead(h)).toBeNull();
  });

  it('머리 · 뺀 것 한 줄 — 비용 전 · 기준 지수 · 시가 뒤 판정 · 검수 없이 규칙대로', () => {
    const d = data();
    const head = headLine(d, Date.parse('2026-11-13T12:00:00Z'));
    expect(head).toContain('판정 214건');
    expect(head).toContain('KOSPI 대비');
    expect(head).toContain('세션 시가 기준 · 비용 전');
    expect(exclusionsLine(d)).toBe('시가 뒤 판정 2건 뺌 · 검수 없이 규칙대로 4건(시간 초과 3 · 비용 한도 1)');
    expect(exclusionsLine(data('US'))).toBeNull();
  });

  it('낮춘 판정 한 줄 — 배치가 AI 최종을 관심으로 낮춘 수(원인별, 서버 수 그대로), 없거나 옛 서버면 없음', () => {
    const d = data();
    expect(d.head?.demoted).toEqual({});
    expect(demotedLine(d)).toBeNull();
    const lowered = { ...d, head: { ...d.head!, demoted: { AI_ADJUST_INVALID: 3 } } };
    expect(demotedLine(lowered)).toBe('AI 최종을 관심으로 낮춘 판정 3건(AI 조정이 검사를 못 넘음 3) — 관심으로 잼');
  });
});
