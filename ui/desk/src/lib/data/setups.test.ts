/**
 * STR-31 §6 셋업 가드 — 차트 겹침(`overlays.setups`)과 셋업 검색(`ui.setup_screen.v1`)을 계약대로 읽는가, 옛 서버(키 없음)는 null,
 * 모르는 상태·역할은 멈추는가, 계약이 정하지 않은 facets 모양은 너그럽게 읽는가.
 */
import { describe, expect, it } from 'vitest';
import { SETUP_OVERLAY_KR, SETUP_SCREEN } from '../fixtures/setups';
import { ContractError } from './guard';
import { pairOfKey, parseSetupOverlay, parseSetupScreen, setupKey, timingShort } from './setups';

const envelope = (data: unknown) => ({
  schema: 'ui.setup_screen.v1',
  snapshot_id: 'f1a0c3e5b7d91f01',
  generated_at: '2026-10-12T06:40:00Z',
  source: { kind: 'MODEL', files: [] },
  data,
});

describe('overlays.setups', () => {
  it('견본이 계약대로 읽힌다 — 상태·선·상자·피벗·러너', () => {
    const ov = parseSetupOverlay(structuredClone(SETUP_OVERLAY_KR), 'ov')!;
    expect(ov.items?.map((i) => [i.setup, i.state])).toEqual([
      ['A2_BOX_BREAKOUT', 'READY'],
      ['C4_SUPPORT_ZONE', 'INVALIDATED'],
      ['A7_DONCHIAN_55', 'EXPIRED'],
    ]);
    const a2 = ov.items![0];
    expect(a2.lines.map((l) => l.role)).toEqual(['ENTRY', 'INVALIDATION', 'HARD_STOP']);
    expect(a2.boxes[0]).toMatchObject({ role: 'BOX', lo: 268500, hi: 276000 });
    expect(a2.runner?.chart_matches_runner).toBe(true);
    expect(ov.items![1].runner).toBeNull();
    expect(ov.items![2].bucket).toBeNull();
    // 러너 적격 표지(서버 우선순위 순)와 판정 봉
    expect(ov.items!.map((i) => i.eligibility)).toEqual([['ELIGIBLE'], ['ELIGIBLE'], ['PRICE_BREAK_OR_GAP_IN_WINDOW']]);
    expect(ov.items![0].judged_at).toBe('2026-09-02');
    // 레이크 게시는 블록 단위(러너 관문 아님, 계약 v1.12)
    expect(ov.lake_listing).toBe('LISTED');
    // 옛 서버(키 없음)는 null — 적격으로 보지 않는다.
    const old = structuredClone(SETUP_OVERLAY_KR) as { items: Record<string, unknown>[] };
    delete old.items[0].eligibility;
    expect(parseSetupOverlay(old, 'ov')!.items![0].eligibility).toBeNull();
  });

  it('옛 서버(키 없음) = null · 계산 못 함 = items null + 사유', () => {
    expect(parseSetupOverlay(undefined, 'ov')).toBeNull();
    const blank = parseSetupOverlay({ rule_version: 'x', items: null, blank_reason: '일봉 아님' }, 'ov')!;
    expect(blank.items).toBeNull();
    expect(blank.blank_reason).toBe('일봉 아님');
  });

  it('모르는 상태·선 역할은 계약 위반', () => {
    const bad = structuredClone(SETUP_OVERLAY_KR);
    (bad.items[0] as Record<string, unknown>).state = 'ARMED';
    expect(() => parseSetupOverlay(bad, 'ov')).toThrow(ContractError);
    const role = structuredClone(SETUP_OVERLAY_KR);
    (role.items[0].lines[0] as Record<string, unknown>).role = 'TARGET';
    expect(() => parseSetupOverlay(role, 'ov')).toThrow(ContractError);
  });

  it('타이밍 짧은·긴 표기 모두 같은 키, 쌍 코드는 다시 셋업·타이밍으로', () => {
    expect(timingShort('T2_LINE_CROSS')).toBe('T2');
    expect(setupKey('A7_DONCHIAN_55', 'T2_LINE_CROSS')).toBe('A7_DONCHIAN_55_T2');
    expect(setupKey('A2_BOX_BREAKOUT', 'T2')).toBe('A2_BOX_BREAKOUT_T2');
    // 복기의 진입 경로 SETUP 코드(서버 = 쌍 코드)
    expect(pairOfKey('A2_BOX_BREAKOUT_T2')).toEqual({ setup: 'A2_BOX_BREAKOUT', timing: 'T2' });
    expect(pairOfKey('D3_DOWNTREND_SUPPORT_LADDER_T4')).toEqual({ setup: 'D3_DOWNTREND_SUPPORT_LADDER', timing: 'T4' });
    expect(pairOfKey('MOMENTUM_52W')).toBeNull();
  });
});

describe('ui.setup_screen.v1', () => {
  it('국장 견본 — 서버 순서·facets 건수(러너 보유 포함)·순위 없음은 null + gap', () => {
    const env = parseSetupScreen(envelope(structuredClone(SETUP_SCREEN.kr)));
    expect(env.data.rows.map((r) => r.symbol)).toEqual(['005930', '000660', '035720']);
    expect(env.data.rows[2].capital_rank).toBeNull();
    expect(env.data.gaps[0].field).toBe('capital_rank');
    expect(env.data.facets.runner).toEqual([{ value: 'HELD', count: 1 }, { value: 'NONE', count: 2 }]);
    expect(env.data.facets.bucket.find((f) => f.value === 'READY')?.count).toBe(2);
    expect(env.data.rows[0].runner?.entry_state).toBe('WATCH');
  });

  it('미장 = 0행 + gap 사유 그대로', () => {
    const env = parseSetupScreen(envelope(structuredClone(SETUP_SCREEN.us)));
    expect(env.data.rows).toEqual([]);
    expect(env.data.gaps[0].reason).toContain('미장 셋업 스캔 실행 없음');
  });

  it('facets 모양은 너그럽게 — [{value,count}] · {값: 수} · 값 목록', () => {
    const data = structuredClone(SETUP_SCREEN.kr) as Record<string, unknown>;
    data.facets = { setup: { A2_BOX_BREAKOUT: 1 }, timing: ['T2', 'T4'], archetype: [{ code: 'BREAKOUT', count: 1 }], bucket: [] };
    const env = parseSetupScreen(envelope(data));
    expect(env.data.facets.setup).toEqual([{ value: 'A2_BOX_BREAKOUT', count: 1 }]);
    expect(env.data.facets.timing).toEqual([{ value: 'T2', count: null }, { value: 'T4', count: null }]);
    expect(env.data.facets.archetype).toEqual([{ value: 'BREAKOUT', count: 1 }]);
    expect(env.data.facets.runner).toEqual([]);
  });

  it('행에 셋업이 없으면 계약 위반', () => {
    const data = structuredClone(SETUP_SCREEN.kr);
    delete (data.rows[0] as Record<string, unknown>).setup;
    expect(() => parseSetupScreen(envelope(data))).toThrow(ContractError);
  });
});
