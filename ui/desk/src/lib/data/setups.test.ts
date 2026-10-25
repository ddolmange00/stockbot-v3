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
    expect(ov.items!.map((i) => i.eligibility)).toEqual([['ELIGIBLE'], ['RUNNER_GATE_EXCLUDED'], ['PRICE_BREAK_UNADJUSTED']]);
    // 러너 관문 결과(02 계약 chart-setups.2026-10-12.1) — 상태·러너 원 코드·원문·세션 그대로
    expect(ov.overlay_rule).toBe('chart-setups.2026-10-12.1');
    expect(ov.items!.map((i) => i.runner_gate?.status)).toEqual(['ADMITTED', 'EXCLUDED', 'NOT_JUDGED']);
    expect(ov.items![1].runner_gate).toMatchObject({ code: 'DESIGNATED', detail: 'INVEST_WARNING observed at 1791758595721750100', session: '2026-08-28' });
    expect(ov.items![2].runner_gate).toMatchObject({ not_judged: 'NO_SIGNAL', runner_session: '2026-09-02' });
    expect(a2.runner?.levels_blank_reason).toBeNull();
    expect(ov.items![0].judged_at).toBe('2026-09-02');
    // 레이크 게시는 블록 단위(러너 관문 아님, 계약 v1.12)
    expect(ov.lake_listing).toBe('LISTED');
    // 옛 서버(키 없음)는 null — 적격으로 보지 않는다.
    const old = structuredClone(SETUP_OVERLAY_KR) as { items: Record<string, unknown>[] };
    delete old.items[0].eligibility;
    delete old.items[0].runner_gate;
    expect(parseSetupOverlay(old, 'ov')!.items![0].eligibility).toBeNull();
    expect(parseSetupOverlay(old, 'ov')!.items![0].runner_gate).toBeNull();
    // 블록의 러너 기록 상태(F3) — 옛 서버(키 없음)는 null
    expect(ov.runner_source).toEqual({ status: 'READY', blank_reason: null });
    const noSrc = structuredClone(SETUP_OVERLAY_KR) as Record<string, unknown>;
    delete noSrc.runner_source;
    expect(parseSetupOverlay(noSrc, 'ov')!.runner_source).toBeNull();
    // 관문 상태는 닫힌 집합 — 모르는 상태는 계약 위반(화면이 짐작해 채우지 않는다)
    const odd = structuredClone(SETUP_OVERLAY_KR) as { items: { runner_gate: Record<string, unknown> }[] };
    odd.items[0].runner_gate.status = 'MAYBE';
    expect(() => parseSetupOverlay(odd, 'ov')).toThrow(ContractError);
  });

  it('옛 서버(키 없음) = null · 계산 못 함 = items null + 사유', () => {
    expect(parseSetupOverlay(undefined, 'ov')).toBeNull();
    const blank = parseSetupOverlay({ rule_version: 'x', items: null, blank_reason: '일봉 아님' }, 'ov')!;
    expect(blank.items).toBeNull();
    expect(blank.blank_reason).toBe('일봉 아님');
    expect(blank.judged_through).toBeNull();
    expect(blank.excluded_tail).toBeNull();
  });

  it('정규장 거래량이 아직 없는 맨 뒤 봉 — 판정한 마지막 날과 뺀 봉(서버 값 그대로)', () => {
    const wire = { ...structuredClone(SETUP_OVERLAY_KR), judged_through: '2026-10-16', excluded_tail: { code: 'REGULAR_VOLUME_UNKNOWN', bars: 1, text: '맨 뒤 1봉 …' }, excluded_tail_blank_reason: null };
    const ov = parseSetupOverlay(wire, 'ov')!;
    expect(ov.judged_through).toBe('2026-10-16');
    expect(ov.excluded_tail).toEqual({ code: 'REGULAR_VOLUME_UNKNOWN', bars: 1, text: '맨 뒤 1봉 …' });
    const none = parseSetupOverlay({ ...structuredClone(SETUP_OVERLAY_KR), judged_through: '2026-10-16', excluded_tail: null }, 'ov')!;
    expect(none.excluded_tail).toBeNull();
  });

  it('FIX-1025 E12 장전 계산의 판정 — 그렸으면 그 시각, 못 그렸으면(코드)·옛 서버면 null', () => {
    const served = parseSetupOverlay({ ...structuredClone(SETUP_OVERLAY_KR), prepared: { basis: 'PREMARKET_BATCH', rule: 'r', computed_at: '2026-10-26T23:31:00.000000Z', run_started_at: '2026-10-26T23:30:00.000000Z' } }, 'ov')!;
    expect(served.prepared_at).toBe('2026-10-26T23:31:00.000000Z');
    const stale = parseSetupOverlay({ ...structuredClone(SETUP_OVERLAY_KR), items: null, blank_reason: '장전 계산 뒤 일봉이 바뀜', prepared: { basis: 'PREMARKET_BATCH', rule: 'r', code: 'PREPARED_STALE' } }, 'ov')!;
    expect(stale.prepared_at).toBeNull();
    expect(stale.blank_reason).toBe('장전 계산 뒤 일봉이 바뀜');
    expect(parseSetupOverlay(structuredClone(SETUP_OVERLAY_KR), 'ov')!.prepared_at).toBeNull();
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
    expect(env.data.rows.map((r) => r.symbol)).toEqual(['005930', '000660', '035720', '003490', '064290', '000100']);
    expect(env.data.screen_rule).toBe('setup-screen.2026-10-12.1');
    expect(env.data.rows[2].capital_rank).toBeNull();
    expect(env.data.gaps[0].field).toBe('capital_rank');
    expect(env.data.facets.runner).toEqual([{ value: 'HELD', count: 3 }, { value: 'NONE', count: 3 }]);
    expect(env.data.facets.bucket.find((f) => f.value === 'READY')?.count).toBe(4);
    expect(env.data.rows[0].runner?.entry_state).toBe('WATCH');
    // 러너 블록은 차트와 같은 모양(가격 = 러너 틱 반올림 문자열), 관문 결과 · 까닭
    expect(env.data.rows[3].runner).toMatchObject({ hard_stop: '29750', levels_blank_reason: null });
    expect(env.data.rows[3].hard_stop).toBe('29759.4230');
    expect(env.data.rows[5].runner).toMatchObject({ entry: null, levels_blank_reason: 'SCENARIO_NOT_BUILT' });
    expect(env.data.rows[2]).toMatchObject({ runner_gate: null, runner_gate_blank_reason: '러너 유니버스 밖 종목 — 러너 관문에 오르지 않음' });
    expect(env.data.rows[4].runner_gate?.status).toBe('EXCLUDED');
    // 판정 세션 · 러너 기록 읽음(F1·F4, 02 6c642ff3)
    expect(env.data.as_of).toBe('2026-10-12');
    expect(env.data.source.runner_source).toEqual({ status: 'READY', blank_reason: null });
    expect(env.data.rows[5].eligibility).toEqual(['NOT_CANDIDATE_SHAPED']);
  });

  it('미장 = 0행 + gap 사유 그대로', () => {
    const env = parseSetupScreen(envelope(structuredClone(SETUP_SCREEN.us)));
    expect(env.data.rows).toEqual([]);
    // 러너 기록을 못 읽으면 runner facet 은 null(모름) — 빈 목록(0건)과 다르다
    expect(env.data.facets.runner).toBeNull();
    expect(env.data.source.runner_source?.status).toBe('NOT_READY');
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
