/**
 * 지도·자료실 화면 논리(순수 함수) — plan/UI.md §5.7 · §21.
 *
 * 연결 강조(대표님 #13 수정): 종목 하나를 고르면 **서버가 `link_kinds` 로 선언한 열**이 같은 종목과 `links` 로 이어진 종목만
 * 강조하고 나머지는 흐린다. 묶음이 `connects: false`(분류 없음)면 그 묶음은 연결이 아니다 — 예전 `/v2` 처럼 전 종목이 다
 * 뜨지 않는다. 관계 세기·점수·순위는 만들지 않는다(값은 서버 행 그대로).
 */
import type { LinkKindCode, MapGroup, MapNode, MarketMapData } from '../../data/atlas';

export interface Connection {
  /** 선택한 종목의 번호. */
  center: number;
  /** 강조할 종목 번호(선택 종목 포함). */
  nodes: Set<number>;
  /** 종류별로 이어진 종목 수(선택 종목 제외). */
  byKind: Partial<Record<LinkKindCode, number>>;
  /** 이 시장 지도 밖 종목과의 연계(다른 시장 등) — 목록으로만 보인다. */
  external: { relation_id: string; market: string | null; code: string; label: string | null }[];
}

type Column = 'sector' | 'industry' | 'fund';

function groupOf(data: MarketMapData, column: Column, index: number | null): MapGroup | null {
  if (index === null) return null;
  const list = column === 'sector' ? data.sectors : column === 'industry' ? data.industries : data.funds;
  return list[index] ?? null;
}

/** 종목 `center` 와 서버가 선언한 방식으로 이어진 종목들. 연결 종류의 상태가 OK 가 아니면 그 종류는 쓰지 않는다. */
export function connected(data: MarketMapData, center: number): Connection {
  const node = data.nodes[center];
  const nodes = new Set<number>([center]);
  const byKind: Partial<Record<LinkKindCode, number>> = {};
  const external: Connection['external'] = [];
  for (const kind of data.link_kinds) {
    if (kind.status !== 'OK') continue;
    if (kind.column !== null) {
      const column = kind.column;
      const mine = node[column];
      const group = groupOf(data, column, mine);
      if (mine === null || group === null || !group.connects) continue;
      let n = 0;
      data.nodes.forEach((other, i) => {
        if (i !== center && other[column] === mine) {
          nodes.add(i);
          n += 1;
        }
      });
      byKind[kind.kind] = n;
    } else if (kind.kind === 'LINKED') {
      let n = 0;
      for (const link of data.links) {
        const ends = [link.a, link.b];
        const self = ends.findIndex((e) => e.market === data.market && e.code === node.code);
        if (self < 0) continue;
        const other = ends[1 - self];
        const index = other.market === data.market ? data.nodes.findIndex((m) => m.code === other.code) : -1;
        if (index >= 0) {
          nodes.add(index);
          n += 1;
        } else {
          external.push({ relation_id: link.relation_id, market: other.market, code: other.code, label: link.label });
        }
      }
      byKind.LINKED = n + external.length;
    }
  }
  return { center, nodes, byKind, external };
}

/** 검색 — 이름·코드에 글자가 든 종목 번호(서버 순서, 최대 `limit`). 화면 필터일 뿐 순위를 매기지 않는다. */
export function search(data: MarketMapData, query: string, limit = 20): number[] {
  const q = query.trim().toLowerCase();
  if (!q) return [];
  const out: number[] = [];
  for (let i = 0; i < data.nodes.length && out.length < limit; i++) {
    const n = data.nodes[i];
    if (n.code.toLowerCase().includes(q) || n.name.toLowerCase().includes(q)) out.push(i);
  }
  return out;
}

/** 묶음 이름 — 이름이 없으면 코드와 사유(이름을 지어내지 않는다). */
export function groupLabel(group: Pick<MapGroup, 'name' | 'code' | 'name_status'>): string {
  if (group.name_status === 'UNASSIGNED') return '분류 없음';
  if (group.name) return group.name;
  return `업종 ${group.code} (이름 미해석)`;
}

/** 시총 글자 — 국장 억원, 미장 달러(단위는 서버 `mcap_unit`). 값이 없으면 null(호출자가 사유를 적는다). */
export function mcapText(value: number | null, unit: string): string | null {
  if (value === null) return null;
  if (unit === 'KRW_100M') {
    if (value >= 10_000) return `${(value / 10_000).toLocaleString('ko-KR', { maximumFractionDigits: 1 })}조원`;
    return `${value.toLocaleString('ko-KR')}억원`;
  }
  if (unit === 'USD_1M') return mcapText(value * 1e6, 'USD');
  if (unit === 'USD') {
    if (value >= 1e12) return `$${(value / 1e12).toLocaleString('en-US', { maximumFractionDigits: 2 })}T`;
    if (value >= 1e9) return `$${(value / 1e9).toLocaleString('en-US', { maximumFractionDigits: 1 })}B`;
    if (value >= 1e6) return `$${(value / 1e6).toLocaleString('en-US', { maximumFractionDigits: 1 })}M`;
    return `$${value.toLocaleString('en-US')}`;
  }
  return `${value.toLocaleString('ko-KR')} ${unit}`;
}

/** 러너가 아는 것 한 줄(값은 서버 bot_states 그대로). */
export function botLine(data: MarketMapData, node: MapNode): string | null {
  if (node.bot === null) return null;
  const s = data.bot_states[node.bot];
  const parts: string[] = [];
  if (s.bound) parts.push('배포 종목');
  if (s.candidates > 0) parts.push(`열린 후보 ${s.candidates}`);
  if (s.held > 0) parts.push(`보유 ${s.held}`);
  return parts.length ? parts.join(' · ') : null;
}

/** 라벨 순서 — 원 반지름 큰 순(같으면 코드). 한 번 계산해 둔다. */
export function labelOrder(nodes: readonly MapNode[]): Int32Array {
  const idx = nodes.map((_, i) => i);
  idx.sort((a, b) => nodes[b].r - nodes[a].r || (nodes[a].code < nodes[b].code ? -1 : 1));
  return Int32Array.from(idx);
}
