/**
 * 표시 평가(세대 29부터 서버가 읽을 때 만든 기준가 · 거리 · 평가 손익 · NAV) — 가드와 표기.
 * 입력은 Rust 생산자 골든(surface_runtime.rs — 러너의 평가 생산 함수로 만든 행을 실제 쓰기 경로로 게시하고
 * 읽기 전용 어댑터로 읽은 값)이다. 화면 쪽은 값을 만들지 않으므로, 여기서 보는 것은 서버 값이 그대로 건너오는지와 bp·R 표기뿐이다.
 */
import { describe, expect, it } from 'vitest';
import { fixtureRuntime, fixtureTopic } from '../fixtures/index';
import { markCell } from '../pages/auto/view';
import { parseRuntimeAccount, parseRuntimeAuto, parseRuntimeDetail, parseRuntimeHealth } from './runtime';
import { bpText, parseMark, rText, ratioText } from './valuation';

const auto = (id: 'runtimeAutoKr' | 'runtimeAutoUs') => parseRuntimeAuto(structuredClone(fixtureTopic('a', id))).data;
/** 목록 줄이 가리키는 서랍(DESK-1101-RUN P0-9 — 자동매매 목록 줄은 누구 · 거리만, 기준가는 셋업 서랍 · 평가는 포지션 서랍). */
const candidateDrawer = (id: string | undefined) => {
  const env = parseRuntimeDetail('candidate', structuredClone(fixtureRuntime('a', { kind: 'candidate', id: id ?? '' })));
  if (env.schema !== 'ui.runtime_candidate.v1') throw new Error(env.schema);
  return env.data.candidate;
};
const positionDrawer = (id: string | undefined) => {
  const env = parseRuntimeDetail('position', structuredClone(fixtureRuntime('a', { kind: 'position', id: id ?? '' })));
  if (env.schema !== 'ui.runtime_position.v1') throw new Error(env.schema);
  return env.data.position;
};

describe('생산자 골든의 기준가·거리·평가 손익', () => {
  // 러너 기록 세대 29부터 서버가 읽을 때 만든다 — 기준가 = 수집기 실시간 시세(허용 시간 밖이면 STALE), 거리 = 시나리오 수준 − 기준가,
  // 로트 평가 = 로트 원장 수량 × 기준가, NAV = 증권사 총평가금액. 화면은 서버 값을 그대로 옮기고 0 을 만들지 않는다.
  it('국장 — 대기 후보의 현재가 · 진입까지 거리 · 보유 평가액 = 서버 값, 수수료 표가 없는 칸 · NAV = 값 없음 + 서버 사유', () => {
    const kr = auto('runtimeAutoKr');
    const row = kr.waiting?.[0];
    const drawer = candidateDrawer(row?.candidate_id);
    expect(drawer.current?.price).toBe('1020');
    expect(drawer.current?.source).toBe('LIVE_QUOTE');
    expect(drawer.current?.status).toBe('LIVE');
    expect(row?.distance?.entry?.distance_bp).toBe(294);
    expect(row?.distance).toEqual(drawer.distance);
    expect(bpText(row?.distance?.entry?.distance_bp ?? null)).toBe('+2.94%');
    const lot = positionDrawer(kr.positions?.[0].position_id).valuation;
    expect(lot?.market_value).toBe('30600');
    expect(lot?.unrealized_gross).toBe('600');
    // 이 골든의 배포 설정은 종목 지도뿐이라 수수료 표가 없다 — 수수료가 드는 칸만 비고, 행 사유는 없다.
    expect(lot?.unrealized_net).toBeNull();
    expect(lot?.blank_reason).toBeNull();
    // 계좌 보유 합계는 증권사 잔고 응답의 보유 행 × 기준가 — 이 골든엔 증권사 응답이 없어 값 없음 + 사유(로트 원장 합으로 메우지 않음).
    expect(kr.valuation?.market_value).toBeNull();
    expect(kr.valuation?.status).toBe('MISSING');
    expect(kr.valuation?.nav_mark).toBeNull();
    expect(kr.valuation?.blank_reason).toMatch(/증권사 총평가금액/);
  });

  it('기준가 칸 — 서버가 STALE 로 실은 값은 그대로 · 경고색(값을 만들지 않는다)', () => {
    const us = auto('runtimeAutoUs');
    const current = candidateDrawer(us.waiting?.[0].candidate_id).current;
    expect(current?.price).toBe('23210');
    expect(current?.status).toBe('STALE');
    expect(us.waiting?.[0].distance?.entry?.distance_bp).toBe(-26);
    const cell = markCell(current!, Date.parse('2023-11-14T22:13:21Z'));
    expect(cell.stale).toBe(true);
    expect(cell.text).toBe('23,210');
    const usLot = positionDrawer(us.positions?.[0].position_id).valuation;
    expect(usLot?.unrealized_net).toBeNull();
    expect(usLot?.blank_reason).toMatch(/로트/);
  });

  it('계좌 모델 — 합산은 MISSING + 사유(0 이 아니다)', () => {
    const acc = parseRuntimeAccount(structuredClone(fixtureTopic('a', 'runtimeAccountKr'))).data;
    expect(acc.combined?.status).toBe('MISSING');
    expect(acc.combined?.total).toBeNull();
    expect(acc.combined?.use).toBe('DISPLAY_ONLY');
    expect(acc.combined?.blank_reason).toMatch(/USD\/KRW/);
    expect(acc.combined?.blank_reason).toMatch(/증권사 총평가금액/);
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

describe('보유 행 기준가 — 증권사 잔고 현재가(BROKER_ROW, 2026-10-28)', () => {
  // 포트폴리오 답은 보유 종목의 기준가 원천에 그 계좌 잔고 행의 현재가를 넣는다 — 가드가 이 원천을 거부하면 답 전체가 깨진다.
  it('파서가 받고, 칸은 서버의 원천 · 시각 · 낡음 사유를 그대로 옮긴다', () => {
    const mark = parseMark(
      {
        price: '76.10',
        source: 'BROKER_ROW',
        as_of: '2026-10-27T16:25:43Z',
        age_sec: 300,
        stale: true,
        status: 'STALE',
        blank_reason: '증권사 잔고 현재가 기준(2026-10-28 01:25:43) — 시세 허용 30초를 넘은 값',
      },
      'mark',
    );
    expect(mark?.source).toBe('BROKER_ROW');
    const cell = markCell(mark, Date.parse('2026-10-27T16:30:43Z'));
    expect(cell.stale).toBe(true);
    expect(cell.tip).toMatch(/^증권사 잔고 현재가 · 잔고 응답 시각 /);
    expect(cell.tip).toMatch(/시세 허용 30초를 넘은 값/);
  });
});

describe('주간거래 · 프리마켓 체결가 기준가(LIVE_QUOTE session · venue, 2026-10-28)', () => {
  // 정민님 "주간거래 시세도 반영해" — 서버가 보유 미장 종목을 주간거래(BAQ·BAY·BAA) · 프리마켓 체결가로 평가하면 그 세션과 거래소를 적는다.
  const now = Date.parse('2026-10-28T02:30:00Z');
  const day = parseMark(
    { price: '475.2500', source: 'LIVE_QUOTE', as_of: '2026-10-28T02:28:30Z', age_sec: 90, stale: false, status: 'LIVE', blank_reason: null, session: 'DAY', venue: 'BAY' },
    'mark',
  );
  it('파서가 세션 · 거래소를 받고, 칸은 그 세션의 체결가 · 체결 시각이라 적는다', () => {
    expect([day?.session, day?.venue]).toEqual(['DAY', 'BAY']);
    expect(markCell(day, now).tip).toMatch(/^주간 거래 체결가 \(BAY\) · 체결 시각 /);
    expect(markCell({ ...day!, session: 'PRE', venue: 'NYS' }, now).tip).toMatch(/^프리마켓 체결가 \(NYS\) · 체결 시각 /);
  });
  it('정규장 시세와 세션을 싣지 않은 답은 원천 말 그대로', () => {
    expect(markCell({ ...day!, session: 'REGULAR', venue: 'NYS' }, now).tip).toMatch(/^수집기 실시간 시세 · 시세 시각 /);
    const bare = parseMark({ price: '1020', source: 'LIVE_QUOTE', as_of: '2026-10-28T02:29:58Z', age_sec: 2, stale: false, status: 'LIVE', blank_reason: null }, 'mark');
    expect([bare?.session, bare?.venue]).toEqual([null, null]);
    expect(markCell(bare, now).tip).toMatch(/^수집기 실시간 시세 · 시세 시각 /);
  });
});
