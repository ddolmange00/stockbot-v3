/**
 * 생산자 없는 칸은 화면에 그리지 않는다(FIX-1021 B6 — 정민님 10-21 "계약 공백은 왜 이렇게 많지") — 서버가 칸까지 정해 보낸 공백 묶음(GapFold)과
 * 공백 한 칸(ContractGap)은 글자를 하나도 그리지 않는다(시스템 › 계약 공백 목록에만 등록).
 */
import { describe, expect, it } from 'vitest';
import { render } from 'svelte/server';
import ContractGap from './ContractGap.svelte';
import GapFold from './GapFold.svelte';

const text = (h: string) => h.replace(/<!--[^>]*-->/g, '').replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ').trim();

describe('계약 공백 — 화면에 그리지 않음', () => {
  it('GapFold — 옛 "아직 없는 항목 n" 접힘 줄 없이 아무 글자도 그리지 않는다', () => {
    const gaps = [
      { field: 'sleeve_targets', reason: '러너가 슬리브 목표를 싣지 않음' },
      { field: 'top_up_allocation', reason: '충전 배분 생산자 없음' },
      { field: 'transition_triggers', reason: '전이 트리거 생산자 없음' },
    ];
    const out = render(GapFold, { props: { gaps, label: (f: string) => f } }).body;
    expect(text(out)).toBe('');
    expect(out).not.toContain('아직 없는');
    expect(out).not.toContain('<details');
  });

  it('ContractGap — 칸 이름 · 사유를 화면에 쓰지 않는다', () => {
    const out = render(ContractGap, { props: { field: '목표 비중', reason: '생산자 없음' } }).body;
    expect(text(out)).toBe('');
  });
});
