import { describe, expect, it } from 'vitest';
import { parseSectorGraph, type SectorGraphData } from '../../data/atlas';
import { atlasEnvelope } from '../../fixtures/index';
import { buildWorld } from './constellation';

const kr = parseSectorGraph(atlasEnvelope('atlasGraphKr')).data;
const us = parseSectorGraph(atlasEnvelope('atlasGraphUs')).data;

describe('공급·고객 선(제3자 추출)은 관계망 그림에 들어가지 않는다', () => {
  it('새 종류의 선이 와도 관계망 노드·선 수가 그대로다', () => {
    const [a, b] = us.rows;
    const supply = {
      kind: 'SUPPLY_CHAIN' as const,
      a: { market: 'US' as const, code: a.code, name: a.name },
      b: { market: 'US' as const, code: b.code, name: b.name },
      basis: '10-K — 제3자 언어모델 추출',
      evidence_url: null,
      review_state: null,
      disclosed_by: 'b' as const,
      provenance: 'THIRD_PARTY_EXTRACTION',
      quality: 'DEGRADED',
      source_id: 'sampoq_sc',
      period: '2026-02-04',
      filing_id: '0000002488-26-000018',
      available_at: '2026-10-03T11:30:13.613115Z',
      available_date: null,
      weight_pct: null,
    };
    const withSupply: SectorGraphData = { ...us, edges: [...us.edges, supply, { ...supply, kind: 'CUSTOMER', disclosed_by: 'a' }] };
    const before = buildWorld(kr, us, 'both');
    const after = buildWorld(kr, withSupply, 'both');
    expect(after.nodes.length).toBe(before.nodes.length);
    expect(after.nodeEdges.length).toBe(before.nodeEdges.length);
    expect(after.nodeEdges.every((e) => e.kind === 'SAME_ISSUER' || e.kind === 'LINKED')).toBe(true);
  });

  it('가드: 새 종류와 출처 필드를 통과시키고, 옛 응답(필드 없음)은 null 로 읽는다', () => {
    const env = structuredClone(atlasEnvelope('atlasGraphUs')) as { data: { edges: Record<string, unknown>[]; rows: unknown[][] } };
    const [a, b] = env.data.rows as [string, string][];
    env.data.edges.push({
      kind: 'CUSTOMER',
      a: { market: 'US', code: a[0], name: a[1] },
      b: { market: 'US', code: b[0], name: b[1] },
      basis: 'x',
      evidence_url: null,
      review_state: null,
      disclosed_by: 'a',
      provenance: 'THIRD_PARTY_EXTRACTION',
      quality: 'DEGRADED',
      source_id: 'sampoq_sc',
      period: '2026-02-04',
      filing_id: null,
      available_at: null,
    });
    const d = parseSectorGraph(env).data;
    const c = d.edges.find((e) => e.kind === 'CUSTOMER');
    expect(c).toMatchObject({ disclosed_by: 'a', provenance: 'THIRD_PARTY_EXTRACTION', quality: 'DEGRADED', source_id: 'sampoq_sc' });
    for (const e of d.edges.filter((x) => x.kind === 'SAME_ISSUER' || x.kind === 'LINKED')) {
      expect(e.disclosed_by).toBeNull();
      expect(e.provenance).toBeNull();
    }
  });
});
