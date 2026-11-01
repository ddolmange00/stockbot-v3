/**
 * `ui.macro_panel.v1` 가드(DESK-1018 C5) — 손 견본(`fixtures/macroPanel.ts`)을 봉투에 싸 계약 가드에 통과시키고, 값 없는 칸 · 낡은 칸 ·
 * 빠진 항목이 서버 값 그대로 오는지 본다(0 으로 메우지 않는다 · 원천 없는 항목은 칸이 아니라 목록).
 */
import { describe, expect, it } from 'vitest';
import { fixtureTopic } from '../fixtures/index';
import { term } from '../glossary';
import { ContractError } from './guard';
import { cellsById, expiryText, MACRO_SECTIONS, parseMacroPanel, sparkPath } from './macroPanel';

type Loose = Record<string, any>;
const raw = (): Loose => structuredClone(fixtureTopic('a', 'macroPanel')) as Loose;

describe('ui.macro_panel.v1 가드', () => {
  it('구획 여섯이 서버 순서로, 요약 칸 id 는 모두 칸으로 있다', () => {
    const d = parseMacroPanel(raw()).data;
    expect(d.sections.map((s) => s.id)).toEqual([...MACRO_SECTIONS]);
    const byId = cellsById(d);
    for (const id of d.summary) expect(byId.has(id), id).toBe(true);
  });

  it('값 없는 칸은 null + 사유 — 0 이 아니다', () => {
    const c = cellsById(parseMacroPanel(raw()).data).get('kr_opt_k200_put_call')!;
    expect(c.value).toBeNull();
    expect(c.value_blank_reason).toBe('아직 수집된 값 없음 — 이 지표의 수집 작업이 값을 쓰지 않음');
    expect(c.points).toEqual([]);
  });

  it('낡은 값은 값 그대로 + stale 과 규칙', () => {
    const c = cellsById(parseMacroPanel(raw()).data).get('us_idx_vix_ovrs_nmix_prpr')!;
    expect(c.value).toBe(18.42);
    expect(c.stale).toBe(true);
    expect(c.stale_rule).toBe('age');
  });

  it('금리 칸은 변화율이 없고 사유가 있다, 2–10 차는 두 입력 칸을 적는다', () => {
    const byId = cellsById(parseMacroPanel(raw()).data);
    const ten = byId.get('us_rate_ust_10y')!;
    expect(ten.change_pct).toBeNull();
    expect(ten.change_pct_blank_reason).not.toBeNull();
    expect(byId.get('us_rate_ust_2s10s')!.inputs).toEqual(['us_rate_ust_10y', 'us_rate_ust_2y']);
  });

  it('스윕 대상이 아닌 lane 은 오늘 등락이 null + 사유, 스윕 lane 은 상태와 함께', () => {
    const byId = cellsById(parseMacroPanel(raw()).data);
    expect(byId.get('QQQ')!.today?.change_pct).toBeNull();
    expect(byId.get('QQQ')!.today?.change_pct_blank_reason).toMatch(/스윕 대상이 아님/);
    expect(byId.get('XLK')!.today?.status).toBe('LIVE');
  });

  it('원천 없는 항목은 칸이 아니라 omitted 목록 — 칸 id 로 나오지 않는다', () => {
    const d = parseMacroPanel(raw()).data;
    const items = d.omitted.flatMap((m) => m.items);
    expect(items).toContain('VIX3M');
    expect(items).toContain('BTC');
    const ids = new Set(cellsById(d).keys());
    for (const x of ['VIX3M', 'BTC', 'COPPER', 'VVIX']) expect(ids.has(x)).toBe(false);
  });

  it('모르는 구획 id 는 계약 위반', () => {
    const r = raw();
    r.data.sections[0].id = 'CRYPTO';
    expect(() => parseMacroPanel(r)).toThrow(ContractError);
  });

  it('용어집: 칸 · 원천 · 주기 · 빠진 항목 말이 있다', () => {
    const d = parseMacroPanel(raw()).data;
    for (const c of cellsById(d).values()) {
      if (c.kind !== 'D1_LANE') expect(term('macroItem', c.id)?.known, c.id).toBe(true);
      expect(term('macroSource', c.source)?.known, c.source).toBe(true);
      expect(term('macroCadence', c.cadence)?.known, c.cadence).toBe(true);
    }
    for (const m of d.omitted) for (const x of m.items.filter((i) => !i.startsWith('TIGER'))) expect(term('macroOmittedItem', x)?.known, x).toBe(true);
  });

  it('K200 옵션 구획: 서버 비율 · 월물 표 · 출처 문구가 그대로, 빈 값은 null + 사유', () => {
    const k = parseMacroPanel(raw()).data.k200_options;
    expect(k.attribution).toBe('한국거래소 통계정보');
    expect(k.session).toBe('2026-10-16');
    expect(k.put_call_volume?.value).toBe(2.0588);
    expect(k.put_call_oi?.put).toBe(2100);
    const nov = k.expiries[0];
    expect(expiryText(nov.expiry)).toBe('2026년 11월물');
    expect(nov.atm_strike).toBe(747.5);
    expect(nov.put_iv).toBeNull();
    expect(nov.put_iv_blank_reason).toMatch(/0 으로/);
    expect(nov.max_oi_call.strike).toBe(747.5);
  });

  it('월물 최종거래일 · 만기까지 거래일은 서버 값 — 달력이 모르면 null + 사유, 싣지 않는 이전 서버도 사유', () => {
    const k = parseMacroPanel(raw()).data.k200_options;
    expect(k.expiries[0]).toMatchObject({ expiry_date: '2026-11-12', sessions_to_expiry: 9, expiry_date_blank_reason: null });
    expect(k.expiries[1].expiry_date).toBeNull();
    expect(k.expiries[1].expiry_date_blank_reason).toMatch(/거래일 달력에 없음/);
    expect(k.expiries[1].sessions_to_expiry_blank_reason).toMatch(/거래일 달력에 없음/);
    const old = raw();
    delete old.data.k200_options.expiries[0].expiry_date;
    delete old.data.k200_options.expiries[0].sessions_to_expiry;
    const e = parseMacroPanel(old).data.k200_options.expiries[0];
    expect([e.expiry_date, e.sessions_to_expiry]).toEqual([null, null]);
    expect(e.expiry_date_blank_reason).toMatch(/싣지 않음/);
    const bad = raw();
    bad.data.k200_options.expiries[0].sessions_to_expiry = 1.5;
    expect(() => parseMacroPanel(bad)).toThrow(ContractError);
  });

  it('K200 옵션 해석: 서버 문장이 그대로, 근월물 · 전체 월물을 scope 로 가르고, 문장 없는 줄은 null + 사유', () => {
    const k = parseMacroPanel(raw()).data.k200_options;
    const r = k.reading!;
    expect(r.authority).toBe('EXPLANATION_ONLY');
    expect(r.lines.filter((l) => l.topic === 'PUT_CALL_OI').map((l) => l.scope)).toEqual(['FRONT_MONTH', 'ALL_MONTHS']);
    expect(r.lines[0].text).toMatch(/^근월물\(2026년 11월물\) 미결제 풋\/콜 0\.23/);
    const skew = r.lines.find((l) => l.topic === 'IV_SKEW')!;
    expect(skew.text).toBeNull();
    expect(skew.text_blank_reason).toMatch(/체결 없는 행/);
    const old = raw();
    delete old.data.k200_options.reading;
    expect(parseMacroPanel(old).data.k200_options.reading).toBeNull();
  });

  it('K200 체인 표: 등가격 행 · 상장되지 않은 옆 · 가운데 없는 월물은 행 없이 사유', () => {
    const [nov, dec] = parseMacroPanel(raw()).data.k200_options.chains;
    expect(nov.rows.filter((r) => r.atm).map((r) => r.strike)).toEqual([747.5]);
    const lone = nov.rows.find((r) => r.strike === 750)!;
    expect(lone.put.listed).toBe(false);
    expect(lone.put.close).toBeNull();
    expect(lone.put.close_blank_reason).toMatch(/상장되지 않음/);
    expect(dec.rows).toEqual([]);
    expect(dec.atm_strike).toBeNull();
    expect(dec.rows_blank_reason).toMatch(/지어내지 않음/);
  });

  it('K200 옵션 구획이 없거나 체인 행의 등가격 표지가 불리언이 아니면 계약 위반', () => {
    const gone = raw();
    delete gone.data.k200_options;
    expect(() => parseMacroPanel(gone)).toThrow(ContractError);
    const bad = raw();
    bad.data.k200_options.chains[0].rows[0].atm = 'YES';
    expect(() => parseMacroPanel(bad)).toThrow(ContractError);
  });

  it('비어 있는 K200 구획(수집 전)은 0 이 아니라 null + 사유', () => {
    const r = raw();
    r.data.k200_options = {
      source: 'KRX_OPENAPI',
      attribution: '한국거래소 통계정보',
      session: null,
      session_blank_reason: { code: 'NOT_READY', text: 'lake 에 KOSPI200 옵션 일별 행이 아직 없음' },
      available_at: null,
      available_at_blank_reason: { code: 'NOT_READY', text: 'lake 에 KOSPI200 옵션 일별 행이 아직 없음' },
      underlying: null,
      underlying_blank_reason: { code: 'NOT_READY', text: 'lake 에 KOSPI200 옵션 일별 행이 아직 없음' },
      scope: 'MONTHLY_REGULAR',
      put_call_volume: null,
      put_call_volume_blank_reason: { code: 'NOT_READY', text: 'lake 에 KOSPI200 옵션 일별 행이 아직 없음' },
      put_call_oi: null,
      put_call_oi_blank_reason: { code: 'NOT_READY', text: 'lake 에 KOSPI200 옵션 일별 행이 아직 없음' },
      expiries: [],
      chains: [],
      degraded_rows: 0,
      stale: null,
      stale_blank_reason: { code: 'NOT_READY', text: 'lake 에 KOSPI200 옵션 일별 행이 아직 없음' },
      stale_rule: null,
      stale_rule_blank_reason: { code: 'NOT_READY', text: 'lake 에 KOSPI200 옵션 일별 행이 아직 없음' },
    };
    const k = parseMacroPanel(r).data.k200_options;
    expect(k.put_call_volume).toBeNull();
    expect(k.put_call_volume_blank_reason).toMatch(/아직 없음/);
    expect(k.expiries).toEqual([]);
  });

  it('미니 선 경로는 점이 둘 이상일 때만', () => {
    expect(sparkPath([['2026-10-15', 1]], 10, 10)).toBeNull();
    expect(sparkPath([['2026-10-15', 1], ['2026-10-16', 2]], 10, 10)).toBe('M0.0,10.0 L10.0,0.0');
  });
});
