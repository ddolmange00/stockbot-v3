import { describe, expect, it } from 'vitest';
import { normalizeReasons } from '../../data/reason';
import { parseCandidateRow, parsePositionRow } from '../../data/runtime';
import runtimeAutoKr from '../../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_auto_kr.json';
import runtimeCandidateKr from '../../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_candidate_kr.json';
import { heldCount, notHeld, notHeldNote, zeroQty } from './view';

describe('수량 0 열린 로트(검수 G-07)', () => {
  it('서버 10진 문자열이 0 인지만 본다', () => {
    expect(['0', '0.000', '-0', '00'].map(zeroQty)).toEqual([true, true, true, true]);
    expect(['30', '0.5', '10.000'].map(zeroQty)).toEqual([false, false, false]);
  });

  it('보유 칸은 실보유와 진입 대기 로트를 따로 센다', () => {
    expect(heldCount([{ qty: '30' }, { qty: '0' }])).toBe('1 · 진입 대기 로트 1');
    expect(heldCount([{ qty: '30' }])).toBe('1');
    expect(heldCount([])).toBe('0');
    expect(heldCount(null)).toBe('—');
  });
});

describe('무효선 X(검수 G-05)', () => {
  it('시나리오의 structure_floor 를 읽는다 — 키가 없으면(옛 서버) null', () => {
    const raw = structuredClone(runtimeCandidateKr.data.candidate) as Record<string, any>;
    raw.scenario.structure_floor = '995';
    expect(parseCandidateRow(raw, 'c').scenario?.structure_floor).toBe('995');
    delete raw.scenario.structure_floor;
    expect(parseCandidateRow(raw, 'c').scenario?.structure_floor).toBeNull();
  });
});

describe('보유 행 무효선 X(c2 x · SB-52 x_blank_reason)', () => {
  it('로트가 얼린 X 를 읽고, 없으면 null + 사유(SB-52 사유 객체는 응답 입구에서 문장) — 키가 없으면(옛 서버) 둘 다 null', () => {
    // 골든의 x_blank_reason 은 {code: NOT_APPLICABLE, text} 객체 — 실화면처럼 parseEnvelope 의 normalizeReasons 를 거쳐 읽는다.
    const raw = normalizeReasons(structuredClone(runtimeAutoKr.data.positions[0])) as Record<string, unknown>;
    expect(parsePositionRow(raw, 'p')).toMatchObject({ x: null, x_blank_reason: '이 로트는 진입 때 구조 무효선 X 를 얼리지 않음' });
    raw.x = '995';
    expect(parsePositionRow(raw, 'p').x).toBe('995');
    delete raw.x;
    delete raw.x_blank_reason;
    expect(parsePositionRow(raw, 'p')).toMatchObject({ x: null, x_blank_reason: null });
  });
});

describe('실보유 여부 = 서버 held(검수 G-07, ec eb0a278fa)', () => {
  it('서버 held 가 먼저 — 없을 때(옛 서버)만 수량 0 으로', () => {
    expect(notHeld({ qty: '30', held: false })).toBe(true);
    expect(notHeld({ qty: '0', held: true })).toBe(false);
    expect(notHeld({ qty: '0', held: null })).toBe(true);
    expect(heldCount([{ qty: '30', held: true }, { qty: '0', held: false }])).toBe('1 · 진입 대기 로트 1');
  });

  it('짧은 말 = 서버 문장의 앞 마디, 툴팁 = 문장 전체', () => {
    const reason = '진입 매수 결과 미확인(UNKNOWN) — 대조가 체결 여부를 정할 때까지 수량 0';
    expect(notHeldNote({ qty: '0', held: false, not_held_reason: reason })).toEqual({ short: '진입 매수 결과 미확인(UNKNOWN)', tip: reason });
    expect(notHeldNote({ qty: '0', held: null }).short).toBe('진입 주문 대기');
  });
});
