/** 시나리오 보드 한 줄 배치(DESK-1018 C7) — 낮은 가격이 왼쪽, 서버 가격만, 둘 미만이면 줄 없음, 가까운 이름표는 위·아래로. */
import { describe, expect, it } from 'vitest';
import { parseScenarioBoard, type BoardRow } from '../../data/scenarioBoard';
import { fixtureRuntime } from '../../fixtures/index';
import { render } from 'svelte/server';
import type { BoardCandidate } from '../../data/scenarioBoard';
import { boardLine, labelRows } from './scenarioBoard';
import ScenarioBoard from './ScenarioBoard.svelte';

const rows = (): BoardRow[] => parseScenarioBoard(fixtureRuntime('a', { kind: 'scenarioBoard', market: 'KR' })).data.rows;
const word = (s: string) => s;

describe('boardLine', () => {
  it('로트 — H < X < 다리 < 평단 < 현재가 순서로 왼쪽부터, 지지·저항 띠는 그 가격 자리', () => {
    const line = boardLine(rows()[0], word, word)!;
    const pos = (key: string) => line.marks.find((m) => m.key === key)!.pos;
    expect(pos('h')).toBeLessThan(pos('x'));
    expect(pos('x')).toBeLessThan(pos('leg1'));
    expect(pos('leg1')).toBeLessThan(pos('leg0'));
    expect(pos('leg0')).toBeLessThan(pos('e'));
    expect(pos('e')).toBeLessThan(pos('mark'));
    expect(Math.min(...line.marks.map((m) => m.pos))).toBeGreaterThanOrEqual(0);
    const watch = line.bands.find((b) => b.key === 'watch')!;
    expect(watch.from).toBeGreaterThan(pos('mark'));
    expect(watch.to).toBeLessThanOrEqual(1);
    expect(line.marks.find((m) => m.key === 'leg0')!.tip).toContain('3주');
    // TP1 · TP2 는 현재가 위, 저항 띠 근처 — 서버 가격 자리 그대로.
    expect(pos('mark')).toBeLessThan(pos('tp1'));
    expect(pos('tp1')).toBeLessThan(pos('tp2'));
    expect(line.marks.some((m) => m.key === 'guard')).toBe(false);
    const guarded = boardLine(rows()[1], word, word)!;
    const gpos = (key: string) => guarded.marks.find((m) => m.key === key)!.pos;
    expect(gpos('h')).toBeLessThan(gpos('guard'));
    expect(gpos('guard')).toBeLessThan(gpos('mark'));
    expect(guarded.marks.find((m) => m.key === 'guard')!.tip).toContain('15주');
  });

  it('후보 — 없는 가격(X · 목표)은 표지가 없다(0 으로 놓지 않음)', () => {
    const line = boardLine(rows()[3], word, word)!;
    expect(line.marks.map((m) => m.key).sort()).toEqual(['e', 'h', 'mark', 'target']);
    const naver = boardLine(rows()[2], word, word)!;
    expect(naver.marks.some((m) => m.key === 'target')).toBe(false);
  });

  it('가격이 하나뿐이면 줄 없음', () => {
    const r = rows()[2];
    const lone = { ...r, levels: { ...r.levels, x: null, h: null, e: null, target: null }, current: r.current };
    expect(boardLine(lone, word, word)).toBeNull();
  });
});

describe('labelRows', () => {
  it('가까운 표지는 위 · 아래 번갈아, 먼 표지는 위', () => {
    const at = (key: string, pos: number) => ({ key, kind: 'e' as const, label: key, price: '1', pos, tip: '' });
    const r = labelRows([at('a', 0.1), at('b', 0.12), at('c', 0.14), at('d', 0.6)]);
    expect([r.get('a'), r.get('b'), r.get('c'), r.get('d')]).toEqual([0, 1, 0, 0]);
  });
});

describe('가격 사다리 한 줄(셋업 표 행 펼침 — FIX-1021 B4)', () => {
  it('그 후보 한 줄만 — E · X · H 표지와 서버 거리, 다른 후보 · 로트는 그리지 않는다', () => {
    const cand = rows().find((r): r is BoardCandidate => r.kind === 'CANDIDATE')!;
    const out = render(ScenarioBoard, { props: { row: cand } }).body;
    expect((out.match(/class="row[ "]/g) ?? []).length).toBe(1);
    expect(out).toMatch(/class="mk e[ "]/);
    for (const other of rows().filter((r) => r.id !== cand.id && r.name)) expect(out).not.toContain(other.name!);
  });
});
