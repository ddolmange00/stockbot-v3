/**
 * 관계망 v2(plan/UI.md §21.1) — 생산자 골든(`rust/stock-host/tests/fixtures/atlas/golden`, surface_atlas.rs)을 같은 가드로 읽고
 * 대표님 2026-09-27 요구를 확인한다: 노드를 누르면 **선택**(정보 + 닿는 선 강조)이지 중심 이동이 아니다 · 섹터 → 분야 → 종목 ·
 * 국장↔미장 대응 분야 · 여러 섹터에 걸친 종목 · 상대강도는 서버 값 그대로(색은 그 값의 표현).
 */
import { describe, expect, it } from 'vitest';
import { parseFieldMembers, parseRelationshipGraph, parseSectorTree, type RelationshipGraphData, type SectorTreeData } from '../../data/atlas';
import { atlasEnvelope, fixtureField, fixtureRelations } from '../../fixtures/index';
import {
  center,
  fieldNode,
  fundNode,
  highlight,
  instNode,
  instrumentGraph,
  neighbours,
  pctText,
  sectorGraph,
  sectorNode,
  select,
  tone,
  type GraphView,
} from './graph';

function tree(): SectorTreeData {
  return parseSectorTree(structuredClone(atlasEnvelope('atlasSectors'))).data;
}

function rel(market: 'KR' | 'US', code: string, depth: 1 | 2): RelationshipGraphData {
  return parseRelationshipGraph(structuredClone(fixtureRelations({ market, code, depth }))).data;
}

describe('선택 ≠ 중심(대표님 2026-09-27)', () => {
  const start: GraphView = { focus: { kind: 'instrument', market: 'KR', code: '005930' }, selected: null };

  it('노드 클릭은 선택만 바꾸고 중심은 그대로다', () => {
    const next = select(start, instNode('KR', '000660'));
    expect(next.focus).toEqual(start.focus);
    expect(next.selected).toBe('I:KR:000660');
    // 다른 노드를 눌러도 중심은 그대로.
    const again = select(next, fieldNode('KR:ELEC'));
    expect(again.focus).toEqual(start.focus);
    expect(again.selected).toBe('F:KR:ELEC');
    // 같은 노드를 다시 누르면 선택만 풀린다.
    expect(select(again, fieldNode('KR:ELEC'))).toEqual({ focus: start.focus, selected: null });
  });

  it('[중심으로]만 중심을 옮기고, 새 중심 노드를 선택한다', () => {
    const moved = center(select(start, instNode('KR', '000660')), { kind: 'sector', id: 'TECH' });
    expect(moved).toEqual({ focus: { kind: 'sector', id: 'TECH' }, selected: sectorNode('TECH') });
  });
});

describe('섹터 중심 — 섹터 → 국장·미장 분야 → 선두, 대응 분야 점선', () => {
  it('정보기술: 국장 분야와 미장 분야가 한 그림, 선언 대응선만 점선으로', () => {
    const t = tree();
    const g = sectorGraph(t, 'TECH', 'both', 20);
    const ids = g.nodes.map((n) => n.id);
    expect(ids).toContain(sectorNode('TECH'));
    expect(ids).toContain(fieldNode('KR:ELEC'));
    expect(ids).toContain(fieldNode('US:Technology|Semiconductors'));
    const cross = g.edges.filter((e) => e.kind === 'CROSS_MARKET_FIELD');
    expect(cross.map((e) => [e.a, e.b])).toEqual([
      [fieldNode('KR:ELEC'), fieldNode('US:Technology|Semiconductors')],
      [fieldNode('KR:ELEC'), fieldNode('US:Technology|Computer Manufacturing')],
    ]);
    expect(cross.every((e) => e.dashed && e.basis === '반도체·전자 기기')).toBe(true);
    // 선두 = 서버가 준 순서(시총 순, 시총 없는 042700 은 선두 아님).
    const leaders = g.edges.filter((e) => e.kind === 'IN_FIELD' && e.a === fieldNode('KR:ELEC')).map((e) => e.b);
    expect(leaders).toEqual([instNode('KR', '005930'), instNode('KR', '000660'), instNode('KR', '247540')]);
  });

  it('색은 서버 값 그대로 — 분야 = 분야 vs 섹터, 선두 = 종목 vs 분야, 값이 없으면 회색 + 사유', () => {
    const t = tree();
    const g = sectorGraph(t, 'TECH', 'both', 20);
    const elec = t.fields.find((f) => f.id === 'KR:ELEC')!;
    const samsung = g.nodes.find((n) => n.id === instNode('KR', '005930'))!;
    expect(samsung.value).toBe(elec.leaders[0].rs.find((r) => r.window === 20)!.vs_field_pct);
    const semis = g.nodes.find((n) => n.id === fieldNode('US:Technology|Semiconductors'))!;
    expect(semis.value).toBeNull();
    expect(semis.valueBlank).toContain('< 3');
    expect(tone(semis.value)).toBe('none');
  });

  it('시장 범위 = 국장만이면 미장 분야와 대응선을 그리지 않는다', () => {
    const g = sectorGraph(tree(), 'TECH', 'KR', 60);
    expect(g.nodes.some((n) => n.market === 'US')).toBe(false);
    expect(g.edges.some((e) => e.kind === 'CROSS_MARKET_FIELD')).toBe(false);
  });

  it('분야를 고르면 그 분야에 닿는 선과 이웃만 강조된다(다른 미장 분야는 흐림)', () => {
    const g = sectorGraph(tree(), 'TECH', 'both', 20);
    const lit = highlight(g, fieldNode('KR:ELEC'))!;
    expect(lit.nodes.has(sectorNode('TECH'))).toBe(true);
    expect(lit.nodes.has(fieldNode('US:Technology|Semiconductors'))).toBe(true);
    expect(lit.nodes.has(instNode('KR', '000660'))).toBe(true);
    expect(lit.nodes.has(fieldNode('US:Technology|Computer Software: Prepackaged Software'))).toBe(false);
    expect(highlight(g, null)).toBeNull();
    // 옆 패널 "그림에서 이어진 것" = 같은 이웃, 관계 종류와 함께.
    const kinds = neighbours(g, fieldNode('KR:ELEC')).map((x) => x.edge.kind);
    expect(new Set(kinds)).toEqual(new Set(['IN_SECTOR', 'IN_FIELD', 'CROSS_MARKET_FIELD']));
  });
});

describe('종목 중심 — 경로 · 동료 · 섹터 ETF · 다른 시장 대응 분야', () => {
  it('삼성전자: 섹터 → 분야 → 동료, 섹터 ETF 점선, 미장 대응 분야와 그 선두', () => {
    const r = rel('KR', '005930', 2);
    const g = instrumentGraph(r, 20, tree());
    const me = g.nodes.find((n) => n.id === instNode('KR', '005930'))!;
    expect(me.center).toBe(true);
    expect(g.edges.some((e) => e.kind === 'IN_SECTOR' && e.a === sectorNode('TECH') && e.b === fieldNode('KR:ELEC'))).toBe(true);
    expect(g.edges.filter((e) => e.kind === 'CROSS_MARKET_FIELD').map((e) => e.b)).toEqual([
      fieldNode('US:Technology|Semiconductors'),
      fieldNode('US:Technology|Computer Manufacturing'),
    ]);
    expect(g.nodes.some((n) => n.id === instNode('US', 'NVDA'))).toBe(true);
    const etf = g.edges.find((e) => e.kind === 'SECTOR_ETF')!;
    expect(etf).toMatchObject({ a: fundNode('KR', '139260'), b: me.id, dashed: true });
    // 섹터 ETF 를 고르면 중심 종목이 강조된다(선택일 뿐 중심 이동 아님).
    expect(highlight(g, fundNode('KR', '139260'))!.nodes.has(me.id)).toBe(true);
  });

  it('여러 섹터에 걸친 종목 — 현대차: 운송장비·부품(산업재) + TIGER 200 경기소비재', () => {
    const r = rel('KR', '005380', 1);
    expect(r.sectors_spanned).toEqual(['INDUSTRIALS', 'DISCRETIONARY']);
    expect(r.memberships.map((m) => [m.kind, m.sector])).toEqual([
      ['FIELD', 'INDUSTRIALS'],
      ['SECTOR_ETF', 'DISCRETIONARY'],
    ]);
    // 1단계는 동료를 싣지 않는다 — 사유와 함께.
    expect(r.field_peers.leaders).toEqual([]);
    expect(r.field_peers.blank_reason).toContain('depth=2');
  });

  it('선택 정보의 원천 — 상대강도·분야 안 자리는 서버 값, 없으면 사유', () => {
    const r = rel('KR', '005930', 2);
    const w20 = r.rs!.windows.find((w) => w.window === 20)!;
    expect(w20.rank_in_field).toEqual({ rank: 3, of: 4 });
    expect(pctText(w20.vs_field_pct, '%p')).toMatch(/^\+/);
    const unclassified = rel('KR', '088980', 1);
    expect(unclassified.path.field).toBeNull();
    expect(unclassified.path.field_blank_reason).toBeTruthy();
  });
});

describe('가드 — 골든', () => {
  it('섹터 계층 · 분야 구성 골든이 계약을 통과한다', () => {
    const t = tree();
    expect(t.taxonomy.review?.state).toBe('PROPOSED');
    expect(t.edge_kinds.find((k) => k.kind === 'SUPPLY_CHAIN')!.markets.every((m) => m.status === 'NO_PRODUCER')).toBe(true);
    const page = parseFieldMembers(structuredClone(fixtureField({ market: 'KR', id: 'KR:ELEC', offset: 0, limit: 30 }))).data;
    expect(page.members.map((m) => m.code)).toEqual(['005930', '000660', '247540', '042700']);
    expect(page.members.filter((m) => m.leader).map((m) => m.code)).toEqual(['005930', '000660', '247540']);
  });

  it('톤 — 부호·크기 3단, 값 없음은 none(0 으로 칠하지 않음)', () => {
    expect(tone(null)).toBe('none');
    expect(tone(0.4)).toBe('up1');
    expect(tone(-3)).toBe('down2');
    expect(tone(7)).toBe('up3');
    expect(pctText(null)).toBeNull();
  });
});
