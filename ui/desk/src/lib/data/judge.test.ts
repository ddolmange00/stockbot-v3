import { describe, expect, it } from 'vitest';
import catalogue from '../../../../../strategies/judge/catalogue.toml?raw';
import { term } from '../glossary';
import { freezeOf, groupJudge, parseJudgeRow, rungCounts } from './judge';

// 서버 analysis/bot.rs judge_json — 로트 하나의 기계 행들(아직 고른 결정 없음: last 없음 · waiting 빈 목록).
const base = {
  entity_kind: 'LOT',
  entity_id: 'KR-PAPER-1:lot:A',
  account_id: 'KR-PAPER-1',
  instrument_id: '005930',
  state_args: {},
  memory: { values: {}, frozen: {}, recorded: {} },
  last: null,
  last_blank_reason: '이 기계가 아직 기본 행 밖의 결정을 고른 적 없음',
  waiting: [],
  table_hash: 'a'.repeat(64),
  decided_at: '2026-10-15T01:00:00.000000Z',
};
const rows = [
  { ...base, machine: 'gate.freeze', state: 'Frozen', state_args: { filing: '2026101500001', receipt_date: '2026-10-14', title: '감자 결정', category: 'capital_reduction', severity: 3, source: 'dart_list_poll' } },
  { ...base, machine: 'ladder', state: 'Ladder', state_args: { rungs: [{ state: 'Planned' }, { state: 'Filled' }, { state: 'Planned' }] } },
  { ...base, machine: 'pm', state: 'Live' },
  { ...base, machine: 'exit', state: 'Holding' },
].map((r, i) => parseJudgeRow(r, `$.judge[${i}]`));

describe('봇 판단 표(G13)', () => {
  it('대상마다 묶고 관리 → 청산 → 사다리 → 동결 순서', () => {
    const groups = groupJudge(rows);
    expect(groups).toHaveLength(1);
    expect(groups[0].rows.map((r) => r.machine)).toEqual(['pm', 'exit', 'ladder', 'gate.freeze']);
    expect(groups[0].rows[0].last).toBeNull();
    expect(groups[0].rows[0].last_blank_reason).toContain('고른 적 없음');
    expect(groups[0].rows[0].waiting).toEqual([]);
    expect(groups[0].rows[0].rungs).toEqual([]);
  });

  it('동결은 gate.freeze 가 Frozen 일 때 그 공시와 함께, 사다리는 다리 상태별 개수', () => {
    expect(freezeOf(rows)).toMatchObject({ title: '감자 결정', receipt_date: '2026-10-14', category: 'capital_reduction', severity: 3 });
    expect(freezeOf(rows.map((r) => (r.machine === 'gate.freeze' ? { ...r, state: 'Clear', state_args: {} } : r)))).toBeNull();
    const ladder = rows.find((r) => r.machine === 'ladder');
    expect(ladder && rungCounts(ladder)).toEqual([
      { state: 'Planned', count: 2 },
      { state: 'Filled', count: 1 },
    ]);
  });

  it('마지막 결정 · 기다림 · 다리마다의 자취(de c800a3a93) — 원자 참 · 거짓 · 모름과 원인 그대로, 판단하지 않은 다리는 둘 다 없음', () => {
    const decided = parseJudgeRow(
      {
        ...base,
        machine: 'zone.resist',
        state: 'Watching',
        last: { row: 'r2', owner: 'zone', code: 'ZONE_TOUCHED', truth: { band_touched: { truth: 'T' }, m15_fresh: { truth: 'U', causes: ['INPUT_MISSING{input=bars}'] } }, at: '2026-10-15T01:00:00.000000Z' },
        last_blank_reason: undefined,
        waiting: [
          { row: 'r3', owner: 'zone', code: null, blocking: [{ atom: 'm15_close_gt_band_hi', truth: 'F' }] },
          { row: 'r4', owner: 'zone', code: 'ZONE_REJECTED', blocking: [{ atom: 'touched_now', truth: 'U', causes: ['INPUT_STALE{input=bars}'] }] },
        ],
      },
      '$.judge[0]',
    );
    expect(decided.last?.code).toBe('ZONE_TOUCHED');
    expect(decided.last?.atoms).toEqual([
      { atom: 'band_touched', truth: 'T', causes: [] },
      { atom: 'm15_fresh', truth: 'U', causes: ['INPUT_MISSING{input=bars}'] },
    ]);
    expect(decided.waiting.map((w) => [w.row, w.code, w.blocking.map((b) => `${b.atom}=${b.truth}`)])).toEqual([
      ['r3', null, ['m15_close_gt_band_hi=F']],
      ['r4', 'ZONE_REJECTED', ['touched_now=U']],
    ]);

    const ladder = parseJudgeRow(
      {
        ...base,
        machine: 'ladder',
        state: 'Ladder',
        state_args: {
          rungs: [
            { id: '1', kind: 'LADDER', state: 'Working', trigger: '68000', last: { row: 'l1', owner: 'ladder', code: 'LADDER_LEG_SENT', truth: {}, at: '2026-10-15T01:00:00.000000Z' }, waiting: [] },
            { id: '2', kind: 'LADDER', state: 'Planned', trigger: '66000' },
          ],
        },
      },
      '$.judge[1]',
    );
    expect(ladder.rungs.map((r) => [r.id, r.state, r.trigger, r.last?.code ?? null, r.waiting])).toEqual([
      ['1', 'Working', '68000', 'LADDER_LEG_SENT', []],
      ['2', 'Planned', '66000', null, null],
    ]);
    expect(rungCounts(ladder)).toEqual([
      { state: 'Working', count: 1 },
      { state: 'Planned', count: 1 },
    ]);
  });

  it('FIX-1025 H5 계획 다리의 예약 범위 · 수량 · 하한 — 러너가 실은 그대로, 없으면 null', () => {
    const ladder = parseJudgeRow(
      {
        ...base,
        machine: 'ladder',
        state: 'Ladder',
        state_args: {
          reserve_reach_floor: 990000,
          reach_floor: '9900.00',
          rungs: [
            { id: 'leg2', kind: 'LADDER', state: 'Planned', trigger: '9850.00', qty: '111', reserve_reach: 'OUT_OF_REACH' },
            { id: 'leg3', kind: 'LADDER', state: 'Planned', trigger: '9950.00', qty: '111', reserve_reach: 'IN_REACH' },
            { id: 'l1', kind: 'LADDER', state: 'Working', trigger: '10000.00' },
          ],
        },
      },
      '$.judge[0]',
    );
    expect(ladder.reach_floor).toBe('9900.00');
    expect(ladder.rungs.map((r) => [r.id, r.reach, r.qty])).toEqual([
      ['leg2', 'OUT_OF_REACH', '111'],
      ['leg3', 'IN_REACH', '111'],
      ['l1', null, null],
    ]);
    // 하한을 러너가 모르면(체결가 · 진입 ATR 없음) null — 화면이 계산하지 않는다.
    const noFloor = parseJudgeRow({ ...base, machine: 'ladder', state: 'Ladder', state_args: { rungs: [] } }, '$.judge[0]');
    expect(noFloor.reach_floor).toBeNull();
    // 범위는 닫힌 집합 — 모르는 값은 계약 위반
    expect(() =>
      parseJudgeRow({ ...base, machine: 'ladder', state: 'Ladder', state_args: { rungs: [{ id: 'x', state: 'Planned', reserve_reach: 'NEAR' }] } }, '$.judge[0]'),
    ).toThrow();
  });

  it('모르는 참값은 계약 위반 — 화면이 짐작하지 않는다', () => {
    expect(() => parseJudgeRow({ ...base, machine: 'pm', state: 'Live', waiting: [{ row: 'r1', owner: 'pm', code: null, blocking: [{ atom: 'price_le_stop', truth: 'MAYBE' }] }] }, '$.judge[0]')).toThrow();
  });

  it('판단 층 술어 표(catalogue.toml)의 술어마다 원자 말이 있다', () => {
    const names = [...catalogue.matchAll(/^\[\[predicate\]\]\s*name = "([^"]+)"/gm)].map((m) => m[1]);
    expect(names.length).toBeGreaterThan(250);
    // 사전에 없는 원자도 say() 는 빈 글이 아닌 자리 글을 돌려준다 — 사전에 있는지(known)로 센다.
    const missing = names.filter((n) => term('judgeAtom', n)?.known !== true);
    expect(missing).toEqual([]);
  });
});
