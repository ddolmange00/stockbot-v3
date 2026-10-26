import { describe, expect, it } from 'vitest';
import { closestEntry, closestStop } from './summary';

describe('자동매매 요약 줄 — 서버 거리 고르기', () => {
  it('가장 가까운 손절 = 가장 작은 서버 bp, 서버 near 그대로', () => {
    const got = closestStop([
      { name: '삼성전자', distance_bp: 262, near: false },
      { name: '한미반도체', distance_bp: 137, near: true },
      { name: '빈 칸', distance_bp: null, near: null },
    ]);
    expect(got).toEqual({ name: '한미반도체', text: '손절까지 −1.37%', near: true, label: '손절까지', value: '−1.37%' });
  });

  it('선 아래(음수 bp)는 "손절선 아래"', () => {
    expect(closestStop([{ name: 'A', distance_bp: -40, near: true }])).toMatchObject({ text: '손절선 아래 0.40%', label: '손절선 아래', value: '0.40%' });
  });

  it('거리가 하나도 없으면 null — 지어내지 않는다', () => {
    expect(closestStop([{ name: 'A', distance_bp: null, near: null }])).toBeNull();
    expect(closestEntry([])).toBeNull();
  });

  it('가장 가까운 E = 절댓값이 가장 작은 서버 bp(부호는 그대로)', () => {
    const got = closestEntry([
      { name: 'SK하이닉스', distance_bp: 94 },
      { name: 'LS ELECTRIC', distance_bp: -315 },
    ]);
    expect(got).toEqual({ name: 'SK하이닉스', text: '진입선까지 +0.94%', label: '진입선까지', value: '+0.94%' });
    expect(closestEntry([{ name: 'B', distance_bp: -12 }])?.text).toBe('진입선까지 −0.12%');
  });
});
