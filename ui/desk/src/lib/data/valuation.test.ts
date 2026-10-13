/**
 * 러너 표시 평가(runtime.sqlite 세대 10) — 가드와 표기.
 * 입력은 Rust 생산자 골든(surface_runtime.rs · surface_review.rs — 러너의 평가 생산 함수로 만든 행을 실제 쓰기 경로로 게시하고
 * 읽기 전용 어댑터로 읽은 값)이다. 화면 쪽은 값을 만들지 않으므로, 여기서 보는 것은 서버 값이 그대로 건너오는지와 bp·R 표기뿐이다.
 */
import { describe, expect, it } from 'vitest';
import { fixtureRuntime, fixtureTopic } from '../fixtures/index';
import { markCell } from '../pages/auto/view';
import { parseRuntimeAccount, parseRuntimeAuto, parseRuntimeDetail, parseRuntimeHealth } from './runtime';
import { bpText, rText, ratioText } from './valuation';

const auto = (id: 'runtimeAutoKr' | 'runtimeAutoUs') => parseRuntimeAuto(structuredClone(fixtureTopic('a', id))).data;

describe('생산자 골든의 러너 기준가·거리·평가 손익', () => {
  it('국장 — 대기 후보의 현재가 = 최근 체결 1 020(신선), 진입까지 거리는 서버 bp, 보유 평가 손익과 NAV', () => {
    const kr = auto('runtimeAutoKr');
    const row = kr.waiting?.[0];
    expect(row?.current?.price).toBe('1020');
    expect(row?.current?.source).toBe('TRADE');
    expect(row?.current?.status).toBe('LIVE');
    // 진입 1 050(4c36461ae 시나리오 축척): (1 050 − 1 020) / 1 020 = 2.941…% → 294 bp(내림) — 서버 값 그대로.
    expect(row?.distance?.entry?.distance_bp).toBe(294);
    const lot = kr.positions?.[0].valuation;
    expect(lot?.market_value).toBe('30600');
    expect(lot?.unrealized_gross).toBe('600');
    expect(kr.valuation?.status).toBe('LIVE');
    expect(kr.valuation?.nav_mark).not.toBeNull();
  });

  it('미장 — 120초 된 호가 기준가는 STALE + 사유(값은 그대로, 칸은 경고색) · 관리 상태만 있는 보유는 평가 없음 사유', () => {
    const us = auto('runtimeAutoUs');
    const mark = us.waiting?.[0].current ?? null;
    expect(mark?.source).toBe('BOOK_MID');
    expect(mark?.status).toBe('STALE');
    expect(mark?.blank_reason).toBeTruthy();
    const cell = markCell(mark, Date.parse('2023-11-14T22:13:21Z'));
    expect(cell.stale).toBe(true);
    expect(cell.text).toBe('23,210');
    // (23 150 − 23 210) / 23 210 = −0.2585…% → −26 bp(내림).
    expect(us.waiting?.[0].distance?.entry?.distance_bp).toBe(-26);
    expect(us.positions?.[0].valuation?.unrealized_net).toBeNull();
    expect(us.positions?.[0].valuation?.blank_reason).toBeTruthy();
  });

  it('계좌 모델 — 환율 없는 골든의 합산은 MISSING + 사유(0 이 아니다)', () => {
    const acc = parseRuntimeAccount(structuredClone(fixtureTopic('a', 'runtimeAccountKr'))).data;
    expect(acc.combined?.status).toBe('MISSING');
    expect(acc.combined?.total).toBeNull();
    expect(acc.combined?.use).toBe('DISPLAY_ONLY');
    expect(acc.combined?.blank_reason).toMatch(/USD\/KRW/);
    expect(acc.lots?.[0].valuation?.market_value).toBe('30600');
  });

  it('시스템 — heartbeat 살아 있음 · 실행 모드는 러너 게시(SHADOW) · heartbeat·모드 공백 줄은 사라졌다', () => {
    const h = parseRuntimeHealth(structuredClone(fixtureTopic('a', 'runtimeSystem'))).data;
    expect(h.heartbeats?.[0].status).toBe('LIVE');
    expect(h.heartbeats?.[0].execution_mode).toBe('SHADOW');
    expect(h.execution_mode?.mode).toBe('SHADOW');
    expect(h.gaps.map((g) => g.field)).not.toContain('runtime_heartbeat');
    expect(h.gaps.map((g) => g.field)).not.toContain('execution_mode');
  });

  it('복기 — 닫힌 로트 집계: 표본 0 코호트는 값 대신 사유, 전체 코호트는 청산 수와 표본 라벨', () => {
    const env = parseRuntimeDetail('review', structuredClone(fixtureRuntime('a', { kind: 'review', market: 'KR' })));
    if (env.schema !== 'ui.runtime_review.v1') throw new Error(env.schema);
    const perf = env.data.performance;
    expect(perf).not.toBeNull();
    const all = perf?.all;
    expect(all?.closed).toBe(env.data.closed_trades_total_count);
    expect(all?.evidence_label).toBe('HOLD');
    for (const c of perf?.cohorts ?? []) {
      if (c.closed === 0) {
        expect(c.win_rate_bp).toBeNull();
        expect(c.blank_reason).toBeTruthy();
      }
    }
    expect(env.data.gaps.map((g) => g.field)).not.toContain('no_trade_outcome_labels');
  });
});

describe('표기 — 서버 bp 를 자를 뿐 계산하지 않는다', () => {
  it('bp → %', () => {
    expect(bpText(686_078)).toBe('+6860.78%');
    expect(bpText(-26)).toBe('-0.26%');
    expect(bpText(0)).toBe('0.00%');
    expect(bpText(null)).toBeNull();
  });

  it('R bp → R · 비율 bp → 배수', () => {
    expect(rText(20_000)).toBe('+2.00R');
    expect(rText(-1_682)).toBe('-0.16R');
    expect(ratioText(19_998)).toBe('1.99');
    expect(rText(null)).toBeNull();
  });
});
