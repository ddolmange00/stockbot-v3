/**
 * 관계망 그래프(§21.2) — Rust 골든(`surface_atlas.rs` 합성 저장소)을 가드로 읽고, 화면 논리가 서버 값만 쓰는지 본다:
 * 세계 좌표 = 서버 상대 좌표의 합(블록 배치만 화면), 선 = 서버가 준 관계, 선택 ≠ 카메라, 색 = 고른 창·기준의 서버 %p.
 */
import { describe, expect, it } from 'vitest';
import { parseRelationshipGraph, parseSectorGraph, type SectorGraphData } from '../../data/atlas';
import { atlasEnvelope, fixtureRelations } from '../../fixtures/index';
import { buildWorld, fieldStandouts, findNodes, lit, monogram, nodeTone, nodeValue, toKey, toSel } from './constellation';
import { tone } from './graph';
import { mcapText } from './view';

const kr = parseSectorGraph(atlasEnvelope('atlasGraphKr')).data;
const us = parseSectorGraph(atlasEnvelope('atlasGraphUs')).data;

const node = (world: ReturnType<typeof buildWorld>, market: 'KR' | 'US', code: string) => {
  const i = world.byKey.get(`${market}:${code}`);
  if (i === undefined) throw new Error(`no ${market}:${code}`);
  return i;
};

describe('가드 — 그래프·카드 골든', () => {
  it('두 시장 그래프 골든이 계약(열 순서 · 번호 범위 · https 근거)을 통과한다', () => {
    const both: SectorGraphData[] = [kr, us];
    for (const d of both) {
      expect(d.status).toBe('READY');
      expect(d.rows.length).toBe(d.counts.in_fields);
      for (const r of d.rows) expect(d.fields[r.field]).toBeTruthy();
      // 이 상대강도는 데스크 관측 — 러너는 읽지 않는다고 서버가 밝힌다(화면은 그 문장 그대로).
      expect(d.rs_desk).toContain('러너는 읽지 않음');
      // 합성 저장소엔 러너 상태 파일이 없다 — 러너 섹터 단면은 NOT_READY 와 이유(빈 순위를 지어내지 않는다).
      expect(d.rs_runner?.status).toBe('NOT_READY');
      expect(d.rs_runner?.blank_reason).toBeTruthy();
      expect(d.rs_runner?.sectors).toEqual([]);
    }
    expect(us.mcap_unit).toBe('USD_1M');
    expect(mcapText(us.rows.find((r) => r.code === 'NVDA')?.mcap ?? null, us.mcap_unit)).toBe('$4.2T');
  });

  it('relations 1단계 골든에 카드 필드(섹터 안 자리 · 비중 · 동일 발행사)가 실린다', () => {
    const samsung = parseRelationshipGraph(fixtureRelations({ market: 'KR', code: '005930', depth: 1 })).data;
    expect(samsung.standing.map((s) => s.window)).toEqual([5, 20, 60]);
    expect(samsung.rs?.desk).toContain('데스크 관측');
    expect(samsung.rs?.runner?.status).toBe('NOT_READY');
    expect(samsung.rs?.runner?.reading).toBeNull();
    expect(samsung.standing.find((s) => s.window === 20)?.rank).not.toBeNull();
    expect(samsung.weights?.field_bp).toBe(kr.rows.find((r) => r.code === '005930')?.w_field_bp);
    // 1단 분석이 없는 합성 저장소 — 52주 위치·판정은 비고 사유가 있다(0 으로 채우지 않는다).
    expect(samsung.position52?.pct).toBeNull();
    expect(samsung.position52?.blank_reason).toBeTruthy();
    const kb = parseRelationshipGraph(fixtureRelations({ market: 'KR', code: '105560', depth: 1 })).data;
    expect(kb.issuers.map((i) => `${i.market}:${i.code}`)).toEqual(['US:KB']);
    expect(kb.issuers[0].evidence_url?.startsWith('https://www.sec.gov/')).toBe(true);
  });
});

describe('세계 — 섹터 블록 → 국장·미장 묶음 → 분야 → 종목', () => {
  const world = buildWorld(kr, us, 'both');

  it('같은 섹터는 한 블록: 국장 묶음 왼쪽 · 미장 묶음 오른쪽, 종목은 제 분야 원 안', () => {
    const tech = world.blocks[world.blockBySector.get('TECH') ?? -1];
    expect(tech.clusters.map((c) => world.clusters[c].market)).toEqual(['KR', 'US']);
    const [a, b] = tech.clusters.map((c) => world.clusters[c]);
    expect(a.x + a.r).toBeLessThan(b.x - b.r);
    for (const n of world.nodes) {
      const f = world.fields[n.field];
      expect(Math.hypot(n.x - f.x, n.y - f.y) + n.r).toBeLessThanOrEqual(f.r + 0.03);
    }
    // 서버가 싣지 않은 분류 없음 종목은 그림에도 없다.
    expect(world.byKey.has('KR:088980')).toBe(false);
  });

  it('선은 서버가 준 관계뿐 — 대응 분야 · 동일 발행사 · 연계 · 다른 섹터 걸침', () => {
    const pair = world.fieldEdges.map((e) => `${world.fields[e.a].id}|${world.fields[e.b].id}`);
    expect(pair).toContain('KR:ELEC|US:Technology|Semiconductors');
    const issuer = world.nodeEdges.find((e) => e.kind === 'SAME_ISSUER');
    expect(issuer && world.nodes[issuer.a].row.code).toBe('105560');
    expect(issuer && world.nodes[issuer.b].row.code).toBe('KB');
    // 현대차·기아 = 운송장비·부품(산업재) + TIGER 200 경기소비재 편입 — 행이 걸친 섹터를 싣고, 그 섹터 블록이 그림에 있을 때만 선이 된다
    // (합성 저장소에는 경기소비재 분야가 없어 선은 없다 — 카드가 이름으로 보인다).
    expect(world.nodes[node(world, 'KR', '005380')].row.spans).toEqual(['DISCRETIONARY']);
    expect(world.nodes[node(world, 'KR', '000270')].row.spans).toEqual(['DISCRETIONARY']);
    expect(world.blockBySector.has('DISCRETIONARY')).toBe(false);
    expect(world.spanEdges).toEqual([]);
  });

  it('국장만 보면 미장 종목과 국장↔미장 선이 없다', () => {
    const only = buildWorld(kr, us, 'KR');
    expect(only.nodes.every((n) => n.market === 'KR')).toBe(true);
    expect(only.fieldEdges).toEqual([]);
    expect(only.nodeEdges.filter((e) => e.kind === 'SAME_ISSUER')).toEqual([]);
  });
});

describe('선택 ≠ 카메라(대표님 2026-09-27)', () => {
  const world = buildWorld(kr, us, 'both');

  it('종목 선택은 그 분야 · 대응 분야 · 동일 발행사 상대만 진하게 한다', () => {
    const samsung = node(world, 'KR', '005930');
    const l = lit(world, { kind: 'node', index: samsung });
    expect(l?.nodes.has(node(world, 'KR', '000660'))).toBe(true);
    expect(l?.nodes.has(node(world, 'US', 'MSFT'))).toBe(false);
    const semis = world.fieldByKey.get('US:US:Technology|Semiconductors') ?? -1;
    expect(l?.fields.has(semis)).toBe(true);
    const kb = lit(world, { kind: 'node', index: node(world, 'KR', '105560') });
    expect(kb?.nodes.has(node(world, 'US', 'KB'))).toBe(true);
    expect(lit(world, null)).toBeNull();
  });

  it('선택은 이름으로 남는다 — 시장 범위를 바꿔 세계를 다시 만들어도 같은 종목', () => {
    const key = toKey(world, { kind: 'node', index: node(world, 'KR', '005930') });
    const krOnly = buildWorld(kr, us, 'KR');
    const sel = toSel(krOnly, key);
    expect(sel && sel.kind === 'node' && krOnly.nodes[sel.index].row.code).toBe('005930');
    expect(toSel(buildWorld(kr, us, 'US'), key)).toBeNull();
  });
});

describe('색 · 강한/약한 · 찾기 — 서버 값의 표현', () => {
  const world = buildWorld(kr, us, 'both');

  it('색 = 고른 창·기준의 서버 %p, 값이 없으면 none(0 으로 칠하지 않음)', () => {
    const row = kr.rows.find((r) => r.code === '005930');
    if (!row) throw new Error('no row');
    expect(nodeValue(row, 20, 'sector')).toBe(row.vs_sector[0]);
    expect(nodeValue(row, 60, 'field')).toBe(row.vs_field[1]);
    const kb = kr.rows.find((r) => r.code === '105560');
    if (!kb) throw new Error('no kb');
    expect(nodeTone(kb, 20, 'sector')).toBe('none');
    expect(tone(0)).toBe('up1');
  });

  it('분야 선두 = 서버 leaders 수만큼 앞(시총 순), 강한 = 서버 값 큰 순', () => {
    const elec = world.fieldByKey.get('KR:KR:ELEC') ?? -1;
    const s = fieldStandouts(world, elec, 20, 'field');
    expect(s.leaders.map((i) => world.nodes[i].row.code)).toEqual(['005930', '000660', '247540']);
    const values = s.strong.map((i) => world.nodes[i].row.vs_field[0] ?? 0);
    expect([...values].sort((a, b) => b - a)).toEqual(values);
  });

  it('찾기는 코드가 같은 종목을 먼저, 두 시장에서', () => {
    expect(world.nodes[findNodes(world, 'nvda')[0]].row.code).toBe('NVDA');
    expect(findNodes(world, '삼성').map((i) => world.nodes[i].row.code)).toContain('005930');
    expect(monogram('KR', { code: '005930', name: '삼성전자' })).toBe('삼');
    expect(monogram('US', { code: 'NVDA', name: 'NVIDIA' })).toBe('NV');
  });
});
