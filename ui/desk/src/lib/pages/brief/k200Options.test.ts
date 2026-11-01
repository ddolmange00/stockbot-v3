/**
 * K200 옵션 구획(FIX-1021 B7 — "옵션은 왜 그냥 표만 띡 나오냐") — 손 견본을 계약 가드로 읽어 서버 렌더(`svelte/server`)로 그린다.
 * 근월 행사가별 미결제 막대(콜 · 풋) · 등가격 IV 기간구조 선 · 월물 표의 최대 미결제 행사가와 수량 · 빈 IV 의 서버 사유 · 표본 적은 월물 표지.
 */
import { describe, expect, it } from 'vitest';
import { render } from 'svelte/server';
import { fixtureTopic } from '../../fixtures/index';
import { parseMacroPanel, type K200Options } from '../../data/macroPanel';
import K200OptionsBlock from './K200OptionsBlock.svelte';
import { ivBlank, ivSmile, ivTerm, oiBars } from './k200View';

type Loose = Record<string, any>;
const raw = (): Loose => structuredClone(fixtureTopic('a', 'macroPanel')) as Loose;
const k200 = (r: Loose = raw()): K200Options => parseMacroPanel(r).data.k200_options;
const html = (k: K200Options, compact = false) => render(K200OptionsBlock, { props: { k, compact } }).body;
const text = (h: string) => h.replace(/<!--[^>]*-->/g, '').replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ');

describe('K200 옵션 그림 배치(k200View)', () => {
  it('근월 막대 = 서버 front_oi 의 전 행사가 콜 · 풋 미결제, 높이는 두 옆 통틀은 최댓값 대비, 빈 값은 막대 없음', () => {
    const k = k200();
    const b = oiBars(k.front_oi, 747.5)!;
    expect(b.expiry).toBe('202611');
    expect(b.max).toBe(3000);
    expect(b.bars.map((x) => x.strike)).toEqual([742.5, 745, 747.5, 750, 752.5]);
    expect(b.bars[2]).toMatchObject({ atm: true, call: 3000, callH: 1, put: 400 });
    expect(b.bars.filter((x) => x.atm)).toHaveLength(1);
    expect(b.bars[0].putH).toBeCloseTo(2600 / 3000);
    // 상장되지 않은 풋 옆 — 0 막대가 아니라 막대 없음, 사유는 서버 문장.
    expect(b.bars[3]).toMatchObject({ put: null, putH: null, putWhy: '그날 이 행사가·옆의 KRX 행이 없음(상장되지 않음)' });
  });

  it('코스피 200 종가 세로선 자리 = 막대 열 가운데 기준(행사가 범위 밖이면 없음)', () => {
    const k = k200();
    // 742.5 … 752.5 다섯 열, 종가 746.4 → (0.5 + 0.39 × 4) / 5
    expect(oiBars(k.front_oi, null, 746.4)!.underlyingX).toBeCloseTo((0.5 + (3.9 / 10) * 4) / 5);
    expect(oiBars(k.front_oi, null, 760)!.underlyingX).toBeNull();
    expect(oiBars(k.front_oi)!.underlyingX).toBeNull();
  });

  it('그림 범위 = 기초자산 ±20 % + 콜 · 풋 최대 미결제 행사가, 밖은 수와 미결제 몫으로', () => {
    const row = (strike: number, c: number | null, p: number | null) => ({ strike, call_oi: c, call_oi_blank_reason: null, put_oi: p, put_oi_blank_reason: null });
    // 기초 900: ±20 % = 720–1,080 · 콜 최대 1,100 · 풋 최대 750 → 720–1,100. 500 · 1,600 은 밖.
    const front = { expiry: '202611', rows: [row(500, 0, 100), row(750, 10, 5969), row(900, 4000, 3000), row(1100, 7293, 0), row(1600, 300, 0)] };
    const b = oiBars(front, 900, 899.78)!;
    expect(b.bars.map((x) => x.strike)).toEqual([750, 900, 1100]);
    expect(b.outside.count).toBe(2);
    expect(b.outside.share).toBeCloseTo(400 / 20672);
    // 범위 안이 다 그려지면 밖 없음.
    expect(oiBars(k200().front_oi, 747.5)!.outside).toEqual({ count: 0, share: null });
  });

  it('IV 스마일 = 행사가 순 콜 · 풋 IV, 빈 값에서 끊긴다', () => {
    const s = ivSmile(k200().chains[0], 746.4)!;
    expect([s.first, s.last, s.lo, s.hi]).toEqual([745, 750, 19.1, 22]);
    // 풋은 747.5 가 비어 745 한 점 · 750 은 상장 안 됨 → 점 하나
    expect(s.putPath).toBe('M0.00 0.00');
    expect(s.callPath.startsWith('M0.00 ')).toBe(true);
    expect(s.underlyingX).toBeCloseTo(0.28);
  });

  it('front_oi 가 없거나(이전 서버) 행이 없으면 막대 없음', () => {
    const r = raw();
    delete r.data.k200_options.front_oi;
    expect(k200(r).front_oi).toBeNull();
    expect(oiBars(null)).toBeNull();
    expect(oiBars({ expiry: '202611', rows: [] })).toBeNull();
  });

  it('IV 기간구조 = 월물 순 콜 · 풋 선, 빈 값에서 끊긴다', () => {
    const t = ivTerm(k200().expiries)!;
    expect(t.points.map((p) => [p.expiry, p.call, p.put])).toEqual([
      ['202611', 19.8, null],
      ['202612', 21, 23],
    ]);
    expect(t.lo).toBe(19.8);
    expect(t.hi).toBe(23);
    expect(t.callPath).toMatch(/^M6\.00 100\.00L94\.00 /);
    // 풋은 첫 월물이 비어 점 하나(선 시작만).
    expect(t.putPath).toBe('M94.00 0.00');
  });

  it('빈 IV — 콜 · 풋 사유가 같으면 한 문장, 다르면 칸마다', () => {
    const [nov] = k200().expiries;
    expect(ivBlank(nov)).toEqual({ both: null, call: null, put: 'KRX 가 0 으로 줌 — 옵션 가격·변동성의 0 은 값이 아님' });
    const both = { ...nov, call_iv: null, call_iv_blank_reason: '체결 없음 — 자리값 IV', put_iv: null, put_iv_blank_reason: '체결 없음 — 자리값 IV' };
    expect(ivBlank(both)).toEqual({ both: '체결 없음 — 자리값 IV', call: null, put: null });
  });
});

describe('K200OptionsBlock 렌더', () => {
  it('근월 막대 · IV 기간구조 · 월물 표가 함께 — 표만 띡 나오지 않는다', () => {
    const out = html(k200());
    const body = text(out);
    expect(out).toMatch(/class="bars[ "]/);
    expect((out.match(/class="col[ "]/g) ?? []).length).toBe(5);
    expect((out.match(/class="bar call[ "]/g) ?? []).length).toBe(5);
    expect((out.match(/class="bar put[ "]/g) ?? []).length).toBe(4);
    // 코스피 200 종가 세로선
    expect(out).toMatch(/class="spot[ "]/);
    expect(body).toContain('2026년 11월물 행사가별 미결제');
    expect(out).toContain('등가격 IV 기간구조');
    expect(out).toMatch(/<path class="call[^"]*" d="M6\.00 100\.00L94\.00/);
    expect(out).toContain('<table');
  });

  it('장중(compact) = 근월 막대만 — 사실 줄 · 기간구조 · 스마일 · 표 없음', () => {
    const out = html(k200(), true);
    expect(out).toMatch(/class="bars[ "]/);
    expect(out).not.toContain('<table');
    expect(out).not.toContain('등가격 IV 기간구조');
    expect(out).not.toContain('IV 스마일');
    expect(text(out)).toContain('그림은 전 거래일 확정 체인');
  });

  it('최대 미결제 행사가와 그 수량을 표에 함께 보인다', () => {
    const body = text(html(k200()));
    expect(body).toContain('747.5 · 3,000계약');
    expect(body).toContain('745.0 · 1,200계약');
    expect(body).toContain('745.0 · 60계약');
  });

  it('빈 IV 칸은 서버 사유 문장을 보인다(— 점만이 아님)', () => {
    const body = text(html(k200()));
    expect(body).toContain('KRX 가 0 으로 줌 — 옵션 가격·변동성의 0 은 값이 아님');
  });

  it('표본 적은 비율(서버 thin_sample — 콜 쪽 합 100계약 미만)은 표지, 값은 그대로 — 이전 서버(표지 없음)면 아무것도 없다', () => {
    const k = k200();
    expect(k.expiries.map((e) => e.put_call_oi.thin_sample)).toEqual([false, true]);
    expect(k.expiries[1].put_call_oi.value).toBeCloseTo(5.5556, 3);
    const body = text(html(k));
    // 12월물 = 풋/콜 미결제 · 풋/콜 거래량 둘 다 콜 쪽 합 100계약 미만.
    expect((body.match(/표본 적음/g) ?? []).length).toBe(2);
    expect(body).toContain('5.56 표본 적음');
    expect(body).toContain('2.00 표본 적음');
    const r = raw();
    const strip = (x: Loose) => delete x.thin_sample;
    strip(r.data.k200_options.put_call_volume);
    strip(r.data.k200_options.put_call_oi);
    for (const e of r.data.k200_options.expiries) [e.put_call_volume, e.put_call_oi].forEach(strip);
    const old = k200(r);
    expect(old.expiries.map((e) => e.put_call_oi.thin_sample)).toEqual([null, null]);
    expect(text(html(old))).not.toContain('표본 적음');
  });

  it('파생 배치(deriv) — 사실 줄 없이 막대 제목에 서버 행사가 범위 · 개수, 표에 최종거래일(서버 날짜 · 거래일) · 풋/콜 거래량', () => {
    const out = render(K200OptionsBlock, { props: { k: k200(), layout: 'deriv' } }).body;
    const body = text(out);
    expect(out).toMatch(/class="k200[^"]* deriv/);
    // 사실 줄(기준 · 코스피 200 · 풋/콜) 없음 — 파생 탭 위 숫자 줄이 대신한다.
    expect(out).not.toContain('class="facts');
    expect(body).not.toContain('기준 2026-10-16');
    expect(body).toContain('2026년 11월물 행사가별 미결제 · 742.5–752.5 · 행사가 5개');
    expect(body).toContain('11-12 · 9거래일');
    expect(body).toContain('풋/콜 거래량');
    // 달력이 모르는 12월물 = 날짜를 짓지 않고 표지(사유는 툴팁).
    expect(body).not.toContain('12-10');
    // 기간구조 = IV 있는 월물만 — 빠진 월물이 있으면 몇 중 몇인지 제목에.
    expect(body).not.toContain('IV 있는');
    const r = raw();
    Object.assign(r.data.k200_options.expiries[1], { call_iv: null, call_iv_blank_reason: '체결 없음', put_iv: null, put_iv_blank_reason: '체결 없음' });
    expect(text(render(K200OptionsBlock, { props: { k: k200(r), layout: 'deriv' } }).body)).toContain('IV 있는 1/2 월물');
  });

  it('근월 체인 행이 없으면 스마일 대신 서버 사유, front_oi 가 없으면 막대 대신 한 줄', () => {
    const r = raw();
    r.data.k200_options.chains = [r.data.k200_options.chains[1]];
    delete r.data.k200_options.front_oi;
    const body = text(html(k200(r)));
    expect(body).toContain('행사가를 지어내지 않음');
    expect(body).not.toContain('막대 끝');
    expect(body).toContain('근월물 행사가별 미결제를 서버가 싣지 않음');
  });
});
