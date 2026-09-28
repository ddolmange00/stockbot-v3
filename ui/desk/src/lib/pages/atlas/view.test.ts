/**
 * 지도·자료실 — 생산자 골든(`rust/stock-host/tests/fixtures/atlas/golden`, surface_atlas.rs)을 같은 가드로 읽고,
 * #13 강조 규칙(서버가 선언한 연결 열 + 연계 목록만, 분류 없음은 잇지 않음)을 확인한다.
 */
import { describe, expect, it } from 'vitest';
import { parseKnowledge, parseMarketMap, parseRelationshipGraph, parseReportLibrary, type MarketMapData } from '../../data/atlas';
import { ContractError } from '../../data/guard';
import { atlasEnvelope, fixtureRelations } from '../../fixtures/index';
import { connected, groupLabel, mcapText, search } from './view';

function map(id: 'atlasMapKr' | 'atlasMapUs'): MarketMapData {
  return parseMarketMap(structuredClone(atlasEnvelope(id))).data;
}

function codes(d: MarketMapData, set: Set<number>): string[] {
  return [...set].map((i) => d.nodes[i].code).sort();
}

describe('연결 강조(#13) — 골든', () => {
  it('국장 005930: 같은 업종 종목 + 같은 섹터 ETF(TIGER 200 IT, P5 원천) + 연계(다른 시장은 목록으로만)', () => {
    const d = map('atlasMapKr');
    const at = d.nodes.findIndex((n) => n.code === '005930');
    const c = connected(d, at);
    expect(codes(d, c.nodes)).toEqual(['000660', '005930', '042700']);
    expect(c.byKind).toEqual({ SECTOR: 2, SECTOR_ETF: 0, LINKED: 1 }); // 139260 의 다른 종목(000660)은 두 펀드에 들어 잇지 않음
    expect(c.external).toEqual([{ relation_id: '005930-NVDA-SEMI_DEMAND', market: 'US', code: 'NVDA', label: '반도체 수요 연계' }]);
    expect(c.nodes.size).toBeLessThan(d.nodes.length);
  });

  it('분류 없는 종목은 아무것도 잇지 않는다(전 종목이 뜨지 않음)', () => {
    const d = map('atlasMapKr');
    const at = d.nodes.findIndex((n) => n.code === '088980');
    expect(d.sectors[d.nodes[at].sector].connects).toBe(false);
    const c = connected(d, at);
    expect(codes(d, c.nodes)).toEqual(['088980']);
    expect(c.byKind.SECTOR).toBeUndefined();
  });

  it('미장 AAPL: 섹터 + 섹터 ETF 편입이 이어지고, 세부 업종이 다르면 잇지 않는다', () => {
    const d = map('atlasMapUs');
    const at = d.nodes.findIndex((n) => n.code === 'AAPL');
    const c = connected(d, at);
    expect(codes(d, c.nodes)).toEqual(['AAPL', 'MSFT', 'NVDA']);
    expect(c.byKind).toEqual({ SECTOR: 2, INDUSTRY: 0, SECTOR_ETF: 2, LINKED: 0 });
  });

  it('미지원 연결 종류(국장 세부 업종)는 쓰지 않는다 — 같은 null 열이 연결이 되지 않게', () => {
    const d = map('atlasMapKr');
    expect(d.link_kinds.filter((k) => k.status === 'UNSUPPORTED').map((k) => k.kind)).toEqual(['INDUSTRY']);
    const at = d.nodes.findIndex((n) => n.code === '035720');
    expect(codes(d, connected(d, at).nodes)).toEqual(['035720']);
  });

  it('국장 섹터 ETF(§23): 한 펀드에 든 종목끼리 잇고, 두 펀드에 든 종목은 어느 쪽에도 잇지 않는다', () => {
    const d = map('atlasMapKr');
    const at = d.nodes.findIndex((n) => n.code === '005380');
    expect(connected(d, at).byKind.SECTOR_ETF).toBe(1);
    expect(d.nodes.find((n) => n.code === '000660')?.fund).toBeNull();
  });
});

describe('가드 — 골든', () => {
  it('네 모델과 관계망 골든이 계약을 통과한다', () => {
    expect(map('atlasMapUs').nodes).toHaveLength(8);
    expect(parseKnowledge(structuredClone(atlasEnvelope('atlasKnowledge'))).data.items).toHaveLength(2);
    const lib = parseReportLibrary(structuredClone(atlasEnvelope('atlasLibrary'))).data;
    expect(lib.inbox.pending).toBe(1);
    expect(lib.broken).toHaveLength(1);
    const rel = parseRelationshipGraph(structuredClone(fixtureRelations({ market: 'KR', code: '005930', depth: 2 }))).data;
    expect(rel.groups[0].members.map((m) => m.code)).toEqual(['000660', '042700']);
    expect(rel.links[0].other).toMatchObject({ market: 'US', code: 'NVDA', name: '엔비디아' });
  });

  it('범위 밖 묶음 번호·https 가 아닌 근거 주소는 계약 불일치', () => {
    const bad = structuredClone(atlasEnvelope('atlasMapKr')) as { data: { rows: unknown[][]; links: { evidence_url: string | null }[] } };
    bad.data.rows[0][3] = 99;
    expect(() => parseMarketMap(bad)).toThrow(ContractError);
    const http = structuredClone(atlasEnvelope('atlasMapKr')) as { data: { links: { evidence_url: string | null }[] } };
    http.data.links[0].evidence_url = 'http://example.com';
    expect(() => parseMarketMap(http)).toThrow(ContractError);
  });
});

describe('표시', () => {
  it('이름 없는 업종은 코드와 사유, 분류 없음은 그대로 말한다', () => {
    expect(groupLabel({ name: null, code: '1028', name_status: 'UNRESOLVED' })).toBe('업종 1028 (이름 미해석)');
    expect(groupLabel({ name: null, code: 'UNASSIGNED', name_status: 'UNASSIGNED' })).toBe('분류 없음');
  });

  it('시총 단위는 서버 단위 그대로(없으면 null)', () => {
    expect(mcapText(4_500_000, 'KRW_100M')).toBe('450조원');
    expect(mcapText(3_400_000_000_000, 'USD')).toBe('$3.4T');
    expect(mcapText(null, 'USD')).toBeNull();
  });

  it('검색은 이름·코드 포함만(순위 없음, 서버 순서)', () => {
    const d = map('atlasMapKr');
    expect(search(d, '삼성').map((i) => d.nodes[i].code)).toEqual(['005930']);
    expect(search(d, '  ')).toEqual([]);
  });
});
