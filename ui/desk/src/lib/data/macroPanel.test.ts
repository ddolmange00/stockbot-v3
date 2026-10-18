/**
 * `ui.macro_panel.v1` 가드(DESK-1018 C5) — 손 견본(`fixtures/macroPanel.ts`)을 봉투에 싸 계약 가드에 통과시키고, 값 없는 칸 · 낡은 칸 ·
 * 빠진 항목이 서버 값 그대로 오는지 본다(0 으로 메우지 않는다 · 원천 없는 항목은 칸이 아니라 목록).
 */
import { describe, expect, it } from 'vitest';
import { fixtureTopic } from '../fixtures/index';
import { term } from '../glossary';
import { ContractError } from './guard';
import { cellsById, MACRO_SECTIONS, parseMacroPanel, sparkPath } from './macroPanel';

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
    expect(c.value_blank_reason).toMatch(/수집 job/);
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

  it('미니 선 경로는 점이 둘 이상일 때만', () => {
    expect(sparkPath([['2026-10-15', 1]], 10, 10)).toBeNull();
    expect(sparkPath([['2026-10-15', 1], ['2026-10-16', 2]], 10, 10)).toBe('M0.0,10.0 L10.0,0.0');
  });
});
