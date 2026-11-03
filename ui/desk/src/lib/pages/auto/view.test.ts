import { describe, expect, it } from 'vitest';
import { normalizeReasons } from '../../data/reason';
import { parseCandidateRow, parsePositionRow } from '../../data/runtime';
// 보유 행 = 포지션 서랍(P-03)의 생산자 골든 — 자동매매 목록 줄은 누구 · 실보유만 싣는다(DESK-1101-RUN P0-9).
import runtimePositionKr from '../../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_position_kr.json';
import runtimeCandidateKr from '../../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_candidate_kr.json';
import { controlLine, decimalText, fillsTodayText, heldCount, notHeld, notHeldNote, raiseCell, scenarioCell, zeroQty, zoneCell } from './view';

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
    // 골든의 KR 로트는 X 960 을 얼렸다.
    const golden = structuredClone(runtimePositionKr.data.position) as Record<string, unknown>;
    expect(parsePositionRow(normalizeReasons(golden), 'p').x).toBe('960');
    // X 를 얼리지 않은 로트 — 서버 사유는 {code: NOT_APPLICABLE, text} 객체, 실화면처럼 parseEnvelope 의 normalizeReasons 를 거쳐 읽는다.
    const why = { code: 'NOT_APPLICABLE', text: '이 로트는 진입 때 구조 무효선 X 를 얼리지 않음' };
    const raw = normalizeReasons({ ...golden, x: null, x_blank_reason: why }) as Record<string, unknown>;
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

describe('§15 보유 행 — 지금 개정 · 존 기계 · 최근 손절 상향(서버 값만)', () => {
  const band = { lo: '1000', hi: '1020', id: 'res-1', strength_milli: null, broke_at: '2026-10-13T01:00:00Z', broke_at_blank_reason: null };
  const zone = {
    rev: 2, x: '995', h: '985', support: band, support_blank_reason: null, watch: null, watch_blank_reason: '지켜보는 저항 띠 없음',
    last: band, last_blank_reason: null, retested: false, pending_add: 'PM_ADD_ZONE_BREAKOUT', pending_add_blank_reason: null, m5_close_over_hi: true,
    touched: false, noted: null, noted_blank_reason: '기록만 한 존 사건 없음', revision_link: 'link-rev-2', revision_link_blank_reason: null,
  };
  it('개정 — 존 기계가 올렸으면 둘 다, 같으면 하나, 옛 서버면 진입 핀만', () => {
    const base = { scenario_id: 'S-1', scenario_revision: 1, scenario_revision_now_blank_reason: null };
    expect(scenarioCell({ ...base, scenario_revision_now: 2, scenario_revision_now_basis: 'ZONE_MACHINE' }).text).toBe('S-1 · 개정 2(진입 1)');
    expect(scenarioCell({ ...base, scenario_revision_now: 1, scenario_revision_now_basis: 'ENTRY_PIN' }).text).toBe('S-1 · 개정 1');
    expect(scenarioCell({ ...base, scenario_revision_now: null, scenario_revision_now_basis: null }).tip).toContain('옛 서버');
  });
  it('존 한 줄 — 개정과 지지 띠, 툴팁에 지금 X·H·지켜보는 띠 사유·요청한 불타기', () => {
    const c = zoneCell({ zone });
    expect(c?.text).toBe('존 개정 2 · 지지 1,000–1,020');
    expect(c?.tip).toContain('지금 X 995');
    expect(c?.tip).toContain('지켜보는 저항 띠 없음');
    expect(c?.tip).toContain('불타기');
    expect(c?.tip).toContain('보유 중 개정 링크 link-rev-2');
    expect(zoneCell({ zone: null })).toBeNull();
  });
  it('존 한 줄 — 봇이 기다리는 것: 지켜보는 띠에 닿음(서버 값 그대로, 거부는 기록만 — 존 익절 없음 T1.7), 기록만 한 사건은 사전 말로', () => {
    const watch = { ...band, id: 'res-2', broke_at: null };
    const touched = zoneCell({ zone: { ...zone, watch, watch_blank_reason: null, touched: true } });
    expect(touched?.text).toBe('존 개정 2 · 지지 1,000–1,020 · 띠 닿음');
    expect(touched?.tip).toContain('거부 판정 가능');
    const waiting = zoneCell({ zone: { ...zone, watch, watch_blank_reason: null, touched: false } });
    expect(waiting?.text).toBe('존 개정 2 · 지지 1,000–1,020');
    expect(waiting?.tip).toContain('아직 안 닿음');
    const noted = zoneCell({ zone: { ...zone, noted: 'ZONE_REJECT_BEFORE_START', revision_link: null, revision_link_blank_reason: '보유 중 개정 없음' } });
    expect(noted?.tip).toContain('기록만 한 사건: 존 기계 시작 전');
    expect(noted?.tip).toContain('보유 중 개정 없음');
  });
  it('최근 상향 — 사유 코드의 화면 말과 존, 없으면 서버 사유, 칸이 없으면 null', () => {
    const raise = { code: 'PM_ZONE_BREAKOUT', decided_at: null, link_id: 'l', level: '985', level_blank_reason: null, zone: { rev: '2', lo: '1000', hi: '1020', x: '995', m5_close_over_hi: true } };
    const c = raiseCell({ last_raise: raise, last_raise_blank_reason: null, zone });
    expect(c?.text).toBe('저항 존 돌파 — 넘은 존 아래로 손절 상향 · 존 1,000–1,020(개정 2)');
    expect(c?.tip).toContain('띠 id res-1');
    expect(raiseCell({ last_raise: null, last_raise_blank_reason: '상향 전', zone: null })).toEqual({ text: '상향 기록 없음', tip: '상향 전' });
    expect(raiseCell({ last_raise: null, last_raise_blank_reason: null, zone: null })).toBeNull();
  });
  it('서버 골든 — KR 로트의 존 기계(저항 띠 지켜보기)를 서버 값 그대로', () => {
    const live = parsePositionRow(normalizeReasons(structuredClone(runtimePositionKr.data.position) as Record<string, unknown>), '$');
    expect(live.scenario_revision_now_basis).toBe('ZONE_MACHINE');
    expect(live.zone?.x).toBe('960');
    expect(live.zone?.watch?.id).toBe('res-kr-1');
    expect(live.zone?.support).toBeNull();
    expect(zoneCell(live)?.text).toBe(`존 개정 ${live.zone?.rev}`);
    expect(zoneCell(live)?.tip).toContain('지켜보는 띠 1,040–1,060');
    // de A5's fields, as the server states them (the golden: watching, not touched, nothing noted or revised).
    expect(live.zone?.touched).toBe(false);
    expect(live.zone?.noted).toBeNull();
    expect(live.zone?.noted_blank_reason).toContain('기록만 한 존 사건 없음');
    expect(live.zone?.revision_link).toBeNull();
    expect(live.zone?.revision_link_blank_reason).toContain('보유 중 개정 없음');
    expect(zoneCell(live)?.tip).toContain('아직 안 닿음');
  });
  it('파서 — 새 칸은 선택(옛 서버 = null), 있으면 모양대로', () => {
    const row = structuredClone(runtimePositionKr.data.position) as Record<string, unknown>;
    // 옛 서버 — §15 칸이 없는 행.
    for (const key of ['scenario_revision_now', 'scenario_revision_now_basis', 'scenario_revision_now_blank_reason', 'zone', 'zone_blank_reason', 'last_raise', 'last_raise_blank_reason']) delete row[key];
    const old = parsePositionRow(normalizeReasons(row), '$');
    expect(old.zone).toBeNull();
    const fresh = parsePositionRow(
      normalizeReasons({ ...row, scenario_revision_now: 2, scenario_revision_now_basis: 'ZONE_MACHINE', zone, last_raise: null, last_raise_blank_reason: { code: 'NOT_APPLICABLE', text: '상향 전' } }),
      '$',
    );
    expect(fresh.scenario_revision_now).toBe(2);
    expect(fresh.zone?.support?.id).toBe('res-1');
    expect(fresh.last_raise_blank_reason).toBe('상향 전');
  });
});

describe('화면 숫자 표기(정민님 10-26 — 92.3500 같은 넷째 자리 금지)', () => {
  it('끝의 0 은 둘째 자리까지만, 1 이상의 셋째 자리 이하는 둘째 자리로 반올림, 1 미만은 그대로', () => {
    expect(decimalText('92.3500')).toBe('92.35');
    expect(decimalText('12.1000')).toBe('12.10');
    expect(decimalText('5260.0000')).toBe('5,260');
    expect(decimalText('229.3182')).toBe('229.32');
    expect(decimalText('-41120.38')).toBe('−41,120.38');
    expect(decimalText('0.1824')).toBe('0.1824');
  });

  it('진입 제어 = 한국어(KILL 글자 없음)', () => {
    const ok = controlLine({ state: 'OK', kill: { engaged: false, reason: null, actor: null }, paused: false, blank_reason: null } as never, null);
    expect(ok.text).toBe('긴급정지 해제 · 신규 진입 가능');
    expect(ok.text).not.toContain('KILL');
  });
});

describe('오늘 체결 수 — 0 건 쪽은 늘어놓지 않는다(정민님 10-28 "매수 0 매도 0 이딴 게")', () => {
  it('있는 쪽만, 하나도 없으면 없음', () => {
    expect(fillsTodayText({ buy: 3, sell: 34 })).toBe('매수 3 · 매도 34');
    expect(fillsTodayText({ buy: 0, sell: 34 })).toBe('매도 34');
    expect(fillsTodayText({ buy: 1200, sell: 0 })).toBe('매수 1,200');
    expect(fillsTodayText({ buy: 0, sell: 0 })).toBe('없음');
  });
});
