/**
 * 브리핑 › 파생 숫자 여섯 · 해석(DESK-1101 §5-3) — 손 견본(매크로 패널 · 시장 방향)을 계약 가드로 읽어 화면 말로 옮기는지 본다.
 * 값은 서버 그대로(만기까지 거래일 · 최종거래일 · 순위 말 · VKOSPI 위치 문장), 없는 값은 null + 어느 답에 무엇이 없는지.
 */
import { describe, expect, it } from 'vitest';
import { render } from 'svelte/server';
import { fixtureTopic } from '../../fixtures/index';
import { desk } from '../../data/client.svelte';
import { parseMacroPanel } from '../../data/macroPanel';
import { parseMarketDirection } from '../../data/marketDirection';
import { DERIV_CELLS, derivFacts, derivReading } from './derivView';
import MacroPanel from './MacroPanel.svelte';

type Loose = Record<string, any>;
const macro = (): Loose => structuredClone(fixtureTopic('a', 'macroPanel')) as Loose;
const direction = (): Loose => structuredClone(fixtureTopic('a', 'marketDirection')) as Loose;
const k200 = (r: Loose = macro()) => parseMacroPanel(r).data.k200_options;
const md = (r: Loose = direction()) => parseMarketDirection(r).data;
const by = (id: string, k = k200(), d: ReturnType<typeof md> | null = md()) => derivFacts(k, d).find((f) => f.id === id)!;

describe('파생 숫자 여섯', () => {
  it('순서 = 코스피 200 · 야간선물 · VKOSPI · 풋/콜 미결제 · 근월물 만기까지 · 콜 최대 미결제', () => {
    expect(derivFacts(k200(), md()).map((f) => f.id)).toEqual(['k200', 'night', 'vkospi', 'putCall', 'expiry', 'maxOi']);
  });

  it('코스피 200 = 옵션 등가격의 기준 종가 · 세션, 야간선물 = 서버 등락 · 크기(상승 빨강)', () => {
    expect(by('k200')).toMatchObject({ value: '746.40', sub: '10.16 (금) 종가', stale: null });
    expect(by('night')).toMatchObject({ value: '+2.63%', tone: 'up', sub: '872.35 · 큰 상승' });
    expect(by('night').tip).toContain('상위 6% 크기');
  });

  it('VKOSPI = 시장 방향 근거 값 + 서버 위치 문장, 낡으면 표지', () => {
    expect(by('vkospi')).toMatchObject({ value: '21.80', sub: '1년 중 62% — 보통 수준', stale: null });
    const r = direction();
    const vk = r.data.markets[0].evidence.find((e: Loose) => e.key === 'KR_VKOSPI');
    Object.assign(vk, { stale: true, as_of: '2026-10-29' });
    expect(by('vkospi', k200(), md(r)).stale).toBe('2026-10-29 값 — 시장 방향 근거가 낡음으로 표시');
    // 같은 값의 매크로 칸이 있으면 그 칸의 서버 낡음 규칙 이름(매크로 패널과 같은 말).
    const cell = parseMacroPanel(macro()).data.sections.flatMap((s) => s.cells).find((c) => c.id === 'kr_mkt_vkospi')!;
    expect(derivFacts(k200(), md(r), cell).find((f) => f.id === 'vkospi')!.stale).toBe('2026-10-29 값 — 국장 일 종가 — 오늘 전 마지막 세션의 종가인지');
  });

  it('풋/콜 미결제 = 전 월물 합(서버 비율) · 서버 순위 말 · 거래량 비율', () => {
    expect(by('putCall')).toMatchObject({ label: '풋/콜 미결제 · 전 월물', value: '0.30', sub: '최근 9거래일 중 2번째로 높음 · 거래량 2.06' });
  });

  it('근월물 만기 = 서버 최종거래일 · 남은 거래일(화면이 달력을 계산하지 않는다), 없으면 서버 사유', () => {
    expect(by('expiry')).toMatchObject({ label: '2026년 11월물 만기까지', value: '거래일 9', sub: '11.12 (목) 최종거래일' });
    const r = macro();
    Object.assign(r.data.k200_options.expiries[0], { sessions_to_expiry: 0 });
    expect(by('expiry', k200(r)).value).toBe('오늘 만기 마감');
    const gone = macro();
    Object.assign(gone.data.k200_options.expiries[0], { expiry_date: null, expiry_date_blank_reason: '달력에 없음', sessions_to_expiry: null, sessions_to_expiry_blank_reason: '달력에 없음' });
    expect(by('expiry', k200(gone))).toMatchObject({ value: null, why: '달력에 없음', sub: '달력에 없음' });
  });

  it('콜 최대 미결제 행사가 · 풋 최대(근월물), 계약 수는 툴팁', () => {
    expect(by('maxOi')).toMatchObject({ value: '747.5', sub: '풋 최대 745.0' });
    expect(by('maxOi').tip).toBe('2026년 11월물 · 콜 3,000계약 · 풋 1,200계약');
  });

  it('답을 아직 받지 않았으면 값 없음 + 어느 답인지(0 이 아니다)', () => {
    const none = derivFacts(null, null);
    expect(none.every((f) => f.value === null)).toBe(true);
    expect(none.find((f) => f.id === 'k200')!.why).toMatch(/옵션 답/);
    expect(none.find((f) => f.id === 'night')!.why).toMatch(/시장 방향 답/);
    const r = direction();
    r.data.night = [];
    expect(by('night', k200(), md(r)).why).toBe('야간 움직임 답에 K200 야간선물 행이 없음');
  });
});

describe('파생 해석', () => {
  it('앞 문장 = 시장 방향 옵션 한 줄(판정 말과 함께), 이어서 옵션 해석 줄 중 문장 있는 줄만', () => {
    const r = derivReading(k200(), md());
    expect(r.lead).toMatchObject({ lean: 'CAUTION', word: '경계' });
    expect(r.lead!.text).toMatch(/^변동성 보통, 풋 미결제가 콜의 1.19배/);
    // 견본 4줄 중 IV 스큐는 문장 없음(서버 사유) — 빼고 3줄.
    expect(r.lines).toHaveLength(3);
    expect(r.lines[0]).toMatch(/^근월물\(2026년 11월물\)/);
    expect(derivReading(null, null)).toEqual({ lead: null, lines: [] });
  });
});

describe('매크로에서 옮긴 칸(§5-10)', () => {
  it('매크로 패널은 K200 옵션 구획 · VKOSPI · K200 풋/콜 칸을 그리지 않는다(파생이 정본), VIX 는 남는다', () => {
    expect(DERIV_CELLS).toEqual(['kr_mkt_vkospi', 'kr_opt_k200_put_call']);
    const before = desk.macroPanel;
    desk.macroPanel = { kind: 'ready', env: parseMacroPanel(macro()), receivedAt: 0, checkedAt: 0 };
    try {
      const out = render(MacroPanel, {}).body;
      expect(out).toContain('미 국채 곡선');
      expect(out).toContain('VIX');
      expect(out).not.toContain('VKOSPI');
      expect(out).not.toContain('행사가별 미결제');
      expect(out).not.toContain('한국거래소 통계정보');
    } finally {
      desk.macroPanel = before;
    }
  });
});
