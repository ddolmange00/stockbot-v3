/** 시스템 › 상태 'AI 선정 사용액' 한 줄 — 서버 값(사용액 · 한도 · 한도 상태 · 마지막 실행)을 글자로만 옮긴다. */
import { describe, expect, it } from 'vitest';
import type { AiSpendData } from '../../data/aiGateOutcome';
import { parseRuntimeDetail } from '../../data/runtime';
import { fixtureRuntime } from '../../fixtures/index';
import { spendParts, usd } from './aiSpend';

const raw = () => structuredClone(fixtureRuntime('a', { kind: 'aiSpend' })) as { data: Record<string, unknown> };
const data = (r: unknown) => parseRuntimeDetail('aiSpend', r).data as AiSpendData;
const NOW = Date.parse('2026-11-13T13:10:00Z');

describe('AI 선정 사용액', () => {
  it('오늘 / 하루 한도 · 이번 달 / 월 한도 · 시장별 실행', () => {
    const parts = spendParts(data(raw()), NOW);
    expect(parts.map((p) => p.text)).toEqual([
      '오늘 선정 $4.12 / $10',
      '이번 달 $38.70 / $200',
      '국장 11-14 세션 일부만 35/38 · 못 함 3 · 21:42',
      '미장 선정 도는 중 21:58부터',
    ]);
    expect(parts.map((p) => p.tone)).toEqual(['ok', 'ok', 'warn', 'ok']);
    expect(parts[1].why).toBe('월 사용액 = AI 선정 · 리포트 · 진입 조언 호출 전부');
    expect(usd(null)).toBe('—');
  });

  it('한도에 닿으면 그렇게 · 끝 기록 없이 오래 도는 실행은 경고', () => {
    const r = raw();
    Object.assign(r.data, { selection_today_usd: 10.4, day_status: 'REACHED' });
    const runs = r.data.runs as Record<string, unknown>[];
    (runs[1].running as Record<string, unknown>).stalled = true;
    const parts = spendParts(data(r), NOW);
    expect(parts[0]).toMatchObject({ text: '오늘 선정 $10.40 / $10 한도 닿음', tone: 'crit' });
    expect(parts[0].why).toContain('규칙대로');
    expect(parts[3]).toMatchObject({ text: '미장 선정 21:58부터 · 끝 기록 없이 3시간 넘음', tone: 'warn' });
  });

  it('실행 기록을 못 읽으면 한 조각과 사유', () => {
    const r = raw();
    Object.assign(r.data, { runs: null, runs_blank_reason: { code: 'NOT_READY', text: 'AI 선정 저장소 없음 — 이 컴퓨터에서 AI 선정 배치가 아직 돈 적 없음' } });
    const parts = spendParts(data(r), NOW);
    expect(parts.at(-1)).toMatchObject({ key: 'runs', tone: 'warn' });
    expect(parts.at(-1)?.why).toContain('저장소 없음');
  });
});
