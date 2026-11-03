/** 관계 포커스(DESK-1018 §3.2) — 관련 있는 종목만, 서버 관계를 구역으로(새 관계 없음), 구역 상한, 결정적 배치·겹침 없음. */
import { describe, expect, it } from 'vitest';
import type { RelationshipGraphData, SectorGraphData } from '../../../data/atlas';
import type { FetchError } from '../../../data/protocol';
import { layoutFocus, radii, textWidth, type Box, type FocusLayout } from './focusLayout';
import { focusModel, focusPhase, type FocusModel, type FocusNode, type Zone } from './focusModel';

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
    const a = layoutFocus(m).placed;
    const b = layoutFocus(m).placed;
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

// ── 11-03 정민님 "이거 글자도 좀 겹친다"(삼성전자, 1707×950) — 이름표 상자(점 + 이름 + 20세션 %)끼리 · 구역 머리끼리 겹치지 않는다 ──

/** 삼성전자 모양 — 공급사 12(2열) · 고객 5 · 테마 12 · 같은 분야 3 · 짝 1 · 연계 1. 이름 · %는 실화면 모양(값은 예시). */
function samsung(long = false): { model: FocusModel; aside: (n: FocusNode) => string | null } {
  const node = (zone: Exclude<Zone, 'center'>, code: string, name: string, mcap: number | null, market: 'KR' | 'US' = 'KR'): FocusNode => ({ key: `${market}:${code}`, market, code, name, zone, mcap, basis: '', strength: null });
  const L = (s: string) => (long ? `${s}홀딩스인터내셔널코퍼레이션` : s);
  const suppliers = ['오픈베이스', '포스코퓨처엠', 'SK스퀘어', '원익IPS', '솔브레인', '동진쎄미켐', '이오테크닉스', '피에스케이', '주성엔지니어링', '테스', '유진테크', '하나머티리얼즈'];
  const customers = ['미래반도체', '대덕전자', '에이디테크놀로지', 'LG전자', '코리아써키트'];
  const themes = ['한미반도체', 'SK하이닉스', '삼성전기', 'DB하이텍', '리노공업', 'ISC', '티씨케이', '하나마이크론', '네패스', 'HPSP', '파크시스템스', '고영'];
  const nodes: FocusNode[] = [
    ...suppliers.map((n, i) => node('supplier', `S${i}`, L(n), 100 + i * 37)),
    ...customers.map((n, i) => node('customer', `C${i}`, L(n), i % 2 ? null : 900 - i * 50)),
    ...['SK하이닉스우', 'LG디스플레이', '삼성SDI'].map((n, i) => node('peer', `P${i}`, L(n), 500 - i)),
    node('cross', 'MU', long ? 'Micron Technology Incorporated Worldwide' : 'Micron Technology', null, 'US'),
    node('near', '005935', L('삼성전자우'), 3000),
    ...themes.map((n, i) => node('theme', `T${i}`, L(n), 200 + i * 11)),
  ];
  const model: FocusModel = { center: { key: 'KR:005930', market: 'KR', code: '005930', name: '삼성전자', zone: 'center', mcap: 4000, basis: '중심 종목', strength: null }, nodes, cut: {} };
  const pcts = ['−28.60%', '−21.50%', '−17.70%', '+3.20%', '+12.45%', '−0.80%'];
  return { model, aside: (n) => (n.market !== 'KR' ? n.market : pcts[n.code.charCodeAt(1) % pcts.length]) };
}

const overlap = (a: Box, b: Box) => Math.min(a.x1, b.x1) - Math.max(a.x0, b.x0) > 0.01 && Math.min(a.y1, b.y1) - Math.max(a.y0, b.y0) > 0.01;

/** 모든 이름표 상자 · 구역 머리 상자가 서로 겹치지 않고 무대 안에 있다 — 겹친 짝을 이름으로 돌려준다(실패 메시지). */
function clashes(lay: FocusLayout): string[] {
  const boxes = [...lay.placed.map((p) => ({ id: `${p.node.zone}:${p.node.name}`, box: p.box })), ...lay.heads.map((h) => ({ id: `머리:${h.zone}`, box: h.box }))];
  const out: string[] = [];
  for (let i = 0; i < boxes.length; i += 1) {
    const b = boxes[i].box;
    if (b.x0 < -lay.width / 2 || b.x1 > lay.width / 2 || b.y0 < -lay.height / 2 || b.y1 > lay.height / 2) out.push(`무대 밖 ${boxes[i].id}`);
    for (let j = i + 1; j < boxes.length; j += 1) if (overlap(b, boxes[j].box)) out.push(`${boxes[i].id} × ${boxes[j].id}`);
  }
  return out;
}

/** 구역이 제 자리 — 공급사 왼쪽 · 고객 오른쪽(가운데 점 기준) · 분야 · 짝 위 · 테마는 공급사 · 고객 · 연계의 가장 낮은 줄 아래(머리 포함). */
function zonesInPlace(lay: FocusLayout): void {
  const of = (z: Zone) => lay.placed.filter((p) => p.node.zone === z);
  const rC = lay.placed[0].r;
  for (const p of of('supplier')) expect(p.box.x1).toBeLessThan(-rC);
  for (const p of of('customer')) expect(p.box.x0).toBeGreaterThan(rC);
  for (const p of [...of('peer'), ...of('cross')]) expect(p.box.y1).toBeLessThan(lay.placed[0].box.y0);
  const midBottom = Math.max(...[...of('supplier'), ...of('customer'), ...of('near'), lay.placed[0]].map((p) => p.box.y1));
  const themeHead = lay.heads.find((h) => h.zone === 'theme');
  const themeTop = Math.min(...of('theme').map((p) => p.box.y0), themeHead ? themeHead.box.y0 : Infinity);
  expect(themeTop).toBeGreaterThan(midBottom);
}

describe('layoutFocus — 이름표 겹침 없음(무대 px)', () => {
  it('삼성전자 모양, 1707×950 창의 무대(≈1250×589) — 겹침 없음 · 공급사 2열 · 테마는 가장 낮은 공급사 · 고객 줄 아래 · 머리는 제 줄', () => {
    const { model, aside } = samsung();
    const lay = layoutFocus(model, { width: 1250, minHeight: 589, labels: true, aside, centerAside: '−3.20%' });
    expect(clashes(lay)).toEqual([]);
    zonesInPlace(lay);
    expect(new Set(lay.placed.filter((p) => p.node.zone === 'supplier').map((p) => Math.round(p.x))).size).toBe(2);
    expect(lay.placed).toHaveLength(1 + model.nodes.length);
    expect(lay.height).toBe(589);
    expect(lay.nameMax).toBe(132);
  });

  it('좁은 데스크 무대(700 · 560) · 넓은 무대(1600)도 겹침 없음 — 열을 줄이고 모자라면 무대를 늘린다', () => {
    const { model, aside } = samsung();
    for (const width of [560, 700, 900, 1600]) {
      const lay = layoutFocus(model, { width, minHeight: 460, labels: true, aside, centerAside: '−3.20%' });
      expect(clashes(lay), `폭 ${width}`).toEqual([]);
      zonesInPlace(lay);
      expect(lay.height).toBeGreaterThanOrEqual(460);
    }
  });

  it('긴 이름 — 이름 상한에서 말줄임, 상자는 상한 폭으로 · 겹침 없음(1250 · 700)', () => {
    const { model, aside } = samsung(true);
    for (const width of [700, 1250]) {
      const lay = layoutFocus(model, { width, minHeight: 589, labels: true, aside, centerAside: '−3.20%' });
      expect(clashes(lay), `폭 ${width}`).toEqual([]);
      zonesInPlace(lay);
      for (const p of lay.placed.slice(1)) expect(p.box.x1 - p.x).toBeLessThanOrEqual(p.r + 6 + lay.nameMax + 6 + textWidth('−28.60%', 11.5, true) + 0.01);
    }
  });

  it('폰(390px — 무대 ≈358, 점만 · 가운데 이름만) — 점끼리 · 가운데 이름표와 겹치지 않음, 가운데 이름은 무대 안', () => {
    for (const long of [false, true]) {
      const { model, aside } = samsung(long);
      const lay = layoutFocus(model, { width: 358, minHeight: 300, labels: false, aside, centerAside: '−3.20%' });
      expect(clashes(lay), long ? '긴 이름' : '보통').toEqual([]);
      expect(lay.heads).toEqual([]);
      zonesInPlace(lay);
    }
  });

  it('같은 입력 = 같은 그림 · 가운데 = 원점 · 목록 순서 = 서버 순서', () => {
    const { model, aside } = samsung();
    const opts = { width: 1100, minHeight: 589, labels: true, aside };
    const a = layoutFocus(model, opts);
    expect(layoutFocus(model, opts)).toEqual(a);
    expect(a.placed[0]).toMatchObject({ x: 0, y: 0 });
    expect(a.placed.slice(1).map((p) => p.node.key)).toEqual(model.nodes.map((n) => n.key));
  });

  it('글자 폭 어림은 위로 넉넉히 — 한글 1em · 고정폭 0.6em 이상', () => {
    expect(textWidth('삼성전자', 12.5)).toBeGreaterThanOrEqual(50);
    expect(textWidth('−21.50%', 11.5, true)).toBeGreaterThanOrEqual(7 * 0.6 * 11.5);
    expect(textWidth('Micron', 12.5)).toBeGreaterThan(textWidth('micron', 12.5));
  });
});
