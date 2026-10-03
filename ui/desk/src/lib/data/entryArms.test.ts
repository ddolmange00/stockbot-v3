/**
 * §18 `ui.runtime_review.v1.entry_arms`(U5 진입 반사실 갈래) — 가드는 Rust 생산자 골든(`surface_review.rs`: 러너 커널로 라벨한
 * 국장 후보 한 개의 세 갈래를 실제 쓰기 경로로 넣은 상태 폴더)을 통과하고, 비율은 서버 문장 안에서만 N·CI 와 함께 나온다.
 */
import { describe, expect, it } from 'vitest';
import { parseRuntimeDetail, type RuntimeReviewData } from './runtime';
import { fixtureRuntime } from '../fixtures/index';
import { ARM_KINDS, parseEntryArms } from './entryArms';
import type { RowDefect } from './guard';

function review(market: 'KR' | 'US'): RuntimeReviewData {
  const env = parseRuntimeDetail('review', structuredClone(fixtureRuntime('a', { kind: 'review', market })));
  if (env.schema !== 'ui.runtime_review.v1') throw new Error(env.schema);
  return env.data;
}

describe('entry_arms 가드', () => {
  it('국장 — 후보 1 · 세 갈래 · 짝 1 = 비율 없음(표본 부족 문장)', () => {
    const r = review('KR');
    const ea = r.entry_arms;
    expect(ea).not.toBeNull();
    if (ea === null) return;
    expect(ea.rows).toBe(3);
    expect(ea.candidates).toBe(1);
    expect(ea.precision_tier).toBe('BAR_ONLY');
    const total = ea.totals[0];
    expect(total.arms.map((a) => a.arm)).toEqual([...ARM_KINDS]);
    const pair = total.comparisons[0];
    expect(pair.pair).toBe('IMMEDIATE_VS_ACTIVE_RULE');
    expect(pair.rate.status).toBe('NO_ESTIMATE');
    expect(pair.rate.rate).toBeNull();
    expect(pair.text).toContain('표본 부족');
    expect(pair.text).not.toContain('%');
    expect(pair.verdict.status).toBe('INSUFFICIENT_SAMPLE');
    const recent = ea.recent[0];
    expect(recent.immediate?.status).toBe('CLOSED');
    expect(recent.active_rule?.status).toBe('NOT_ENTERED');
    expect(recent.active_rule?.r_net_bp).toBe(0);
    expect(r.defects).toEqual([]);
  });

  it('미장 — 기록 0 은 사실(구획이 null 이 아니고 사유가 있다)', () => {
    const ea = review('US').entry_arms;
    expect(ea?.rows).toBe(0);
    expect(ea?.blank_reason).toBeTruthy();
  });

  it('옛 서버(필드 없음)는 null, 깨진 최근 행은 그 행만 결함', () => {
    expect(parseEntryArms(undefined, 'data.entry_arms', [])).toBeNull();
    const raw = structuredClone(fixtureRuntime('a', { kind: 'review', market: 'KR' })) as { data: { entry_arms: { recent: unknown[] } } };
    raw.data.entry_arms.recent.push({ candidate_id: 'broken' });
    const defects: RowDefect[] = [];
    const parsed = parseEntryArms(raw.data.entry_arms, 'data.entry_arms', defects);
    expect(parsed?.recent.length).toBe(1);
    expect(defects.length).toBe(1);
  });
});
