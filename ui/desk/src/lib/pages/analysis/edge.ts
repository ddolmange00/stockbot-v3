/**
 * 존 호버에 덧붙이는 조건부 빈도 줄(MEA-16) — 서버 `overlays.edge_stats` 의 값을 정해진 문장 틀에 넣을 뿐이다(LLM·화면 계산 없음).
 * 비율은 언제나 표본 수(N·유효 표본)와 Wilson 95% 신뢰구간을 함께 쓰고, 서버가 추정하지 않은 묶음(`NO_ESTIMATE`)은
 * "표본 부족(N=…)" 으로만 쓴다. 관측 전용 — 매매 판단 입력이 아니다.
 */
import type { EdgeEstimate, EdgeGroup, EdgeScope, EdgeStats } from '../../data/edge';

const count = (n: number): string => Math.floor(n).toLocaleString('ko-KR');
const pct = (v: number): string => `${Math.round(v * 100)}%`;

/** "42% (N=31·유효 28, CI 26–60%)" · 표본 적음 경고 · 또는 "표본 부족(N=7)". */
export function rateText(e: EdgeEstimate): string {
  if (e.rate === null || e.ci_lo === null || e.ci_hi === null || e.n_eff === null || e.status === 'NO_ESTIMATE') {
    return `표본 부족(N=${count(e.n)})`;
  }
  const n = Math.floor(e.n_eff) < e.n ? `N=${count(e.n)}·유효 ${count(e.n_eff)}` : `N=${count(e.n)}`;
  const warn = e.status === 'LOW_SAMPLE' ? ' · 표본 적음' : '';
  return `${pct(e.rate)} (${n}, CI ${Math.round(e.ci_lo * 100)}–${pct(e.ci_hi)})${warn}`;
}

function find(scope: EdgeScope | null, kind: string, side: string, condition: string): EdgeGroup | null {
  return scope?.groups.find((g) => g.kind === kind && g.side === side && g.condition === condition) ?? null;
}

function scopeText(label: string, scope: EdgeScope | null, group: EdgeGroup | null): string {
  if (!scope) return `${label} 통계 없음`;
  if (group) return `${label} ${rateText(group.overall)}`;
  if (scope.blank_reason && scope.groups.length === 0) return `${label} 통계 없음(${scope.blank_reason})`;
  return `${label} 사건 없음`;
}

/** 서버 `zones[]` 의 존 하나에 해당하는 줄 — 그 존이 목록에 없으면 빈 목록. */
export function edgeZoneLines(stats: EdgeStats | null | undefined, zoneId: string): string[] {
  const z = stats?.zones.find((e) => e.zone_id === zoneId);
  if (!stats || !z) return [];
  if (z.condition === null) return [`조건부 빈도 — ${z.blank_reason ?? '조건 밖'}`];
  const role = z.side === 'BULL' ? '지지' : '저항';
  const nth = z.condition === 'FIRST' ? '첫 리테스트' : `${z.ordinal ?? ''}번째 리테스트`;
  const move = z.side === 'BULL' ? '반등' : '반락';
  const horizon = stats.horizon_bars ?? '—';
  const target = stats.target_atr ?? '—';
  const self = find(stats.self, z.kind, z.side, z.condition);
  const market = find(stats.market, z.kind, z.side, z.condition);
  const lines = [
    `${role} ${nth} → ${horizon}봉 안 ${target} ATR ${move} 먼저 · ${scopeText('이 종목', stats.self, self)} · ${scopeText('시장', stats.market, market)}`,
  ];
  const estimated = (g: EdgeGroup | null): EdgeGroup | null => (g && g.overall.rate !== null ? g : null);
  const detail = estimated(market) ?? estimated(self);
  if (detail) {
    const parts: string[] = [];
    if (detail.stable !== null) parts.push(`전후반 ${detail.stable ? '일치' : '불일치'}`);
    if (detail.recent) parts.push(`최근 250세션 ${rateText(detail.recent)}`);
    if (detail.bars_to_hit) parts.push(`${move}까지 중앙 ${detail.bars_to_hit.p50}봉`);
    const who = detail === market ? `시장${stats.market?.as_of ? `(${stats.market.as_of} 기준)` : ''}` : '이 종목';
    if (parts.length) lines.push(`${who} ${parts.join(' · ')} · 관측 전용`);
  }
  return lines;
}
