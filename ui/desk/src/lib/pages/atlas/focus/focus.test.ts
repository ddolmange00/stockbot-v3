/** 관계 포커스(DESK-1018 §3.2) — 관련 있는 종목만, 서버 관계를 구역으로(새 관계 없음), 구역 상한, 결정적 배치·겹침 없음. */
import { describe, expect, it } from 'vitest';
import type { RelationshipGraphData, SectorGraphData } from '../../../data/atlas';
import type { FetchError } from '../../../data/protocol';
import { layoutFocus, radii } from './focusLayout';
import { focusModel, focusPhase } from './focusModel';

const end = (code: string) => ({ market: 'KR' as const, code, name: `종목${code}` });
function doc(): SectorGraphData {
  const row = (code: string, mcap: number | null, r20: number | null) => ({ code, name: `종목${code}`, field: 0, mcap, ret: [r20, null] });
  return {
    market: 'KR',
    rows: [row('005930', 4000, 1), row('000660', 1500, -1), row('009150', 120, 2), row('066570', 140, null), row('999990', 10, 0)],
    // 지도 문서는 같은 발행사 · 연계 자산 선만(2026-11-01 — 공급·고객 선은 관계 응답 `supply_edges`).
    edges: [{ kind: 'SAME_ISSUER', a: end('005930'), b: end('005935'), basis: '같은 발행사', weight_pct: null }],
  } as unknown as SectorGraphData;
}
const SUPPLY_EDGES = [
  // 000660 이 005930 에 판다(사는 쪽 005930 = 중심 → 000660 은 공급사).
  { kind: 'SUPPLY_CHAIN', a: end('000660'), b: end('005930'), basis: '사업보고서 매입처 표', weight_pct: '12.50' },
  // 005930 이 066570 에 판다(중심이 파는 쪽 → 고객).
  { kind: 'CUSTOMER', a: end('005930'), b: end('066570'), basis: '사업보고서 매출처 표', weight_pct: null },
  // 중심과 상관없는 간선은(서버가 걸러 주지만) 들어와도 구역에 오르지 않는다.
  { kind: 'CUSTOMER', a: end('009150'), b: end('999990'), basis: 'x', weight_pct: null },
];
function rel(peers = 3): RelationshipGraphData {
  return {
    market: 'KR',
    code: '005930',
    center: { code: '005930', name: '삼성전자' },
    path: { field: { id: 'semi', name: '반도체', market: 'KR' } },
    issuers: [],
    supply_edges: SUPPLY_EDGES,
    field_peers: { leaders: [{ code: '005930', name: '삼성전자', mcap: 4000, is_center: true, rs: [] }, ...Array.from({ length: peers }, (_, i) => ({ code: `10000${i}`, name: `동료${i}`, mcap: 100 - i, is_center: false, rs: [] }))], below: [] },
    counterparts: [{ field: { id: 'us_semi', market: 'US', name: 'Semiconductors' }, basis: '선언 대응', leaders: [{ code: 'NVDA', name: 'NVIDIA', mcap: null, is_center: null, rs: [] }] }],
    themes: [{ id: 'SEMICONDUCTOR', ko: '반도체', weight_bp: 2500, etfs: 4, funds_read: 4, as_of: '2026-10-19', peers: [{ code: '000660', name: 'SK하이닉스', weight_bp: 2100, etfs: 4 }, { code: '009150', name: '삼성전기', weight_bp: 300, etfs: 2 }], members_total: 30 }],
  } as unknown as RelationshipGraphData;
}

describe('focusModel', () => {
  it('관계가 있는 종목만 — 공급사·고객은 서버 a(파는 쪽)/b(사는 쪽)로, 상관없는 간선은 없음, 한 종목은 한 구역', () => {
    const m = focusModel(doc(), rel());
    const zone = (code: string) => m.nodes.find((n) => n.code === code)?.zone;
    expect(zone('000660')).toBe('supplier');
    expect(zone('066570')).toBe('customer');
    expect(zone('005935')).toBe('near');
    expect(zone('999990')).toBeUndefined();
    expect(zone('009150')).toBe('theme');
    expect(zone('NVDA')).toBe('cross');
    expect(m.nodes.filter((n) => n.code === '000660')).toHaveLength(1);
    expect(m.nodes.find((n) => n.code === '000660')!.strength).toBe(12.5);
    expect(m.nodes.some((n) => n.code === '005930')).toBe(false);
  });

  it('구역마다 상한 — 넘친 수를 센다', () => {
    const m = focusModel(doc(), rel(20), 12);
    expect(m.nodes.filter((n) => n.zone === 'peer')).toHaveLength(12);
    expect(m.cut.peer).toBe(8);
  });
});

describe('focusPhase', () => {
  // 2026-11-01 국장: 지도 문서가 '형식 불일치'(재시도 없는 실패)인데 관계망은 뼈대만 끝없이 — 오류를 받는 중으로 숨기지 않는다.
  const contract: FetchError = { kind: 'contract', status: null, message: '계약 불일치 — $.data.clusters[7].fields[2]: 분야 번호 기대, 숫자 19 받음', path: '/api/v1/atlas/graph?market=KR', retrying: false };
  it('지도 문서가 실패면 그 오류 — 관계 응답 오류보다 먼저', () => {
    expect(focusPhase(false, contract, null, false)).toEqual({ kind: 'doc-error', error: contract });
    expect(focusPhase(false, contract, '관계 응답 실패', false)).toEqual({ kind: 'doc-error', error: contract });
  });
  it('지도 문서를 받는 중 · 관계를 받는 중 = 받는 중, 둘 다 있으면 그림', () => {
    expect(focusPhase(false, null, null, false)).toEqual({ kind: 'loading' });
    expect(focusPhase(true, null, null, false)).toEqual({ kind: 'loading' });
    expect(focusPhase(true, null, null, true)).toEqual({ kind: 'ready' });
  });
  it('지도 문서가 있으면(옛 값 · 다시 받다 실패) 관계 응답의 오류 또는 그림', () => {
    expect(focusPhase(true, contract, '관계 응답 실패', false)).toEqual({ kind: 'rel-error', message: '관계 응답 실패' });
    expect(focusPhase(true, contract, null, true)).toEqual({ kind: 'ready' });
  });
});

describe('layoutFocus', () => {
  it('중심 = 원점 · 같은 입력은 같은 그림 · 원끼리 크게 겹치지 않음 · 공급사는 왼쪽 고객은 오른쪽', () => {
    const m = focusModel(doc(), rel(6));
    const a = layoutFocus(m);
    const b = layoutFocus(m);
    expect(a.map((p) => [Math.round(p.x), Math.round(p.y)])).toEqual(b.map((p) => [Math.round(p.x), Math.round(p.y)]));
    expect(a[0]).toMatchObject({ x: 0, y: 0 });
    for (let i = 0; i < a.length; i += 1)
      for (let j = i + 1; j < a.length; j += 1) {
        const d = Math.hypot(a[i].x - a[j].x, a[i].y - a[j].y);
        expect(d).toBeGreaterThan((a[i].r + a[j].r) * 0.8);
      }
    const sup = a.find((p) => p.node.zone === 'supplier')!;
    const cus = a.find((p) => p.node.zone === 'customer')!;
    expect(sup.x).toBeLessThan(0);
    expect(cus.x).toBeGreaterThan(0);
    expect(radii(m)[0]).toBeGreaterThan(Math.max(...radii(m).slice(1)));
  });
});
