/**
 * 러너 표시 평가(runtime.sqlite 세대 10) — 가드와 표기.
 * 입력은 Rust 생산자 골든(surface_runtime.rs — 러너의 평가 생산 함수로 만든 행을 실제 쓰기 경로로 게시하고
 * 읽기 전용 어댑터로 읽은 값)이다. 화면 쪽은 값을 만들지 않으므로, 여기서 보는 것은 서버 값이 그대로 건너오는지와 bp·R 표기뿐이다.
 */
import { describe, expect, it } from 'vitest';
import { fixtureTopic } from '../fixtures/index';
import { markCell } from '../pages/auto/view';
import { parseRuntimeAccount, parseRuntimeAuto, parseRuntimeHealth } from './runtime';
import { bpText, rText, ratioText } from './valuation';

const auto = (id: 'runtimeAutoKr' | 'runtimeAutoUs') => parseRuntimeAuto(structuredClone(fixtureTopic('a', id))).data;

describe('생산자 골든의 러너 기준가·거리·평가 손익', () => {
  // 러너 기록 세대 29부터 러너 표시 평가(현재가 · 거리 · 평가 손익 · NAV)를 저장하지 않는다 — 서버는 값 없이 그 사유를 싣고, 화면은 0 을 만들지 않는다.
  const RETIRED = /러너 기록 세대 29부터 저장하지 않음/;

  it('국장 — 대기 후보의 현재가 · 진입까지 거리 · 보유 평가 손익 · NAV = 값 없음 + 서버 사유', () => {
    const kr = auto('runtimeAutoKr');
    const row = kr.waiting?.[0];
    expect(row?.current?.price).toBeNull();
    expect(row?.current?.status).toBe('MISSING');
    expect(row?.current?.blank_reason).toMatch(RETIRED);
    expect(row?.distance?.entry).toBeNull();
    expect(row?.distance?.blank_reason).toMatch(RETIRED);
    const lot = kr.positions?.[0].valuation;
    expect(lot?.market_value).toBeNull();
    expect(lot?.unrealized_gross).toBeNull();
    expect(lot?.blank_reason).toMatch(RETIRED);
    expect(kr.valuation?.status).toBe('MISSING');
    expect(kr.valuation?.nav_mark).toBeNull();
    expect(kr.valuation?.blank_reason).toMatch(RETIRED);
  });

  it('기준가 칸 — 서버가 STALE 로 실은 값은 그대로 · 경고색(값을 만들지 않는다)', () => {
    const cell = markCell(
      { price: '23210', source: 'BOOK_MID', status: 'STALE', quality: null, as_of: '2023-11-14T22:11:21Z', published_at: null, age_sec: 120, stale: true, blank_reason: '120초 된 호가' },
      Date.parse('2023-11-14T22:13:21Z'),
    );
    expect(cell.stale).toBe(true);
    expect(cell.text).toBe('23,210');
    const us = auto('runtimeAutoUs');
    expect(us.waiting?.[0].current?.price ?? null).toBeNull();
    expect(us.positions?.[0].valuation?.unrealized_net).toBeNull();
    expect(us.positions?.[0].valuation?.blank_reason).toMatch(RETIRED);
  });

  it('계좌 모델 — 합산은 MISSING + 사유(0 이 아니다)', () => {
    const acc = parseRuntimeAccount(structuredClone(fixtureTopic('a', 'runtimeAccountKr'))).data;
    expect(acc.combined?.status).toBe('MISSING');
    expect(acc.combined?.total).toBeNull();
    expect(acc.combined?.use).toBe('DISPLAY_ONLY');
    expect(acc.combined?.blank_reason).toMatch(/USD\/KRW/);
    expect(acc.combined?.blank_reason).toMatch(RETIRED);
    expect(acc.lots?.[0].valuation?.market_value).toBeNull();
  });

  it('시스템 — heartbeat 살아 있음 · 실행 모드는 러너 게시(SHADOW) · heartbeat·모드 공백 줄은 사라졌다', () => {
    const h = parseRuntimeHealth(structuredClone(fixtureTopic('a', 'runtimeSystem'))).data;
    expect(h.heartbeats?.[0].status).toBe('LIVE');
    expect(h.heartbeats?.[0].execution_mode).toBe('SHADOW');
    expect(h.execution_mode?.mode).toBe('SHADOW');
    expect(h.gaps.map((g) => g.field)).not.toContain('runtime_heartbeat');
    expect(h.gaps.map((g) => g.field)).not.toContain('execution_mode');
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
