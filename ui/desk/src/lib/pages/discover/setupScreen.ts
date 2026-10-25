/**
 * 셋업 검색(`/auto/setups` — 2026-10-21 v2 전 `/discover/setups`, STR-31 §6 · plan/UI.md §5.3 셋업) 화면 말 — 순수 함수.
 * 요약 건수·거름 선택지는 서버 facets 그대로(화면이 세지 않는다), 순서는 서버 행 순서 그대로(다시 매기지 않는다),
 * 코드는 용어집 문장으로(말줄임 없음).
 */
import type { SetupFacet, SetupScreenData, SetupScreenRow } from '../../data/setups';
import { setupKey } from '../../data/setups';
import { say, type Domain } from '../../glossary';
import { reasonText } from '../../blank';
import { eligibilityText, excludedLabel, gateNote, levelsBlankText, runnerLevels } from '../analysis/setups';
import type { OverlayContent } from '../../shell/overlay.svelte';

/** 거름 칸 — 서버 facets 의 칸 이름과 용어집. */
export const FILTERS = [
  { key: 'setup', label: '셋업', domain: 'setup' },
  { key: 'timing', label: '타이밍', domain: 'setupTiming' },
  { key: 'archetype', label: '원형', domain: 'setupArchetype' },
  { key: 'bucket', label: '버킷', domain: 'setupBucket' },
] as const satisfies readonly { key: keyof SetupScreenData['facets']; label: string; domain: Domain }[];
export type FilterKey = (typeof FILTERS)[number]['key'];
export type Filters = Record<FilterKey, string | null>;
export const NO_FILTERS: Filters = { setup: null, timing: null, archetype: null, bucket: null };

const countOf = (f: SetupFacet) => (f.count === null ? '' : ` ${f.count}`);

/** 한 facets 칸을 요약 글로 — `원형 — 돌파 1 · 눌림 1`. 칸이 비면 null. */
function part(title: string, facets: readonly SetupFacet[], domain: Domain): string | null {
  if (!facets.length) return null;
  return `${title} — ${facets.map((f) => `${say(domain, f.value, f.value)}${countOf(f)}`).join(' · ')}`;
}

/** 맨 위 한 줄 요약 — 원형별 · 버킷별 · 러너 보유(서버 facets 건수 그대로). 셋 다 비면 null. */
export function summaryLine(d: Pick<SetupScreenData, 'facets'>): string | null {
  const parts = [
    part('원형', d.facets.archetype, 'setupArchetype'),
    part('버킷', d.facets.bucket, 'setupBucket'),
    d.facets.runner === null ? '러너 — 러너 기록을 읽지 못해 건수 없음' : part('러너', d.facets.runner, 'setupRunner'),
  ].filter((p): p is string => p !== null);
  return parts.length ? parts.join(' / ') : null;
}

/** 거름 선택지 — 서버 facets 값과 건수(용어집 말 + 건수). */
export function filterOptions(d: Pick<SetupScreenData, 'facets'>, key: FilterKey): { value: string; label: string }[] {
  const domain = FILTERS.find((f) => f.key === key)!.domain;
  return d.facets[key].map((f) => ({ value: f.value, label: `${say(domain, f.value, f.value)}${countOf(f)}` }));
}

/** 러너 기록을 못 읽었으면 그 짧은 한 줄과 서버 사유(툴팁) — 읽었거나 옛 서버면 null. */
export function runnerSourceLine(d: Pick<SetupScreenData, 'source'>): { text: string; tip: string } | null {
  const r = d.source.runner_source;
  if (!r || r.status === 'READY') return null;
  return { text: `봇 기록 ${say('status', r.status, r.status)}`, tip: reasonText(r.blank_reason, r.status) };
}

/** 걸린 거름을 사람 말로 — 0행일 때 "무엇 때문에 없는지". 하나도 없으면 null. */
export function activeFilters(filters: Filters): string | null {
  const parts = FILTERS.filter((f) => filters[f.key]).map((f) => `${f.label} ${say(f.domain, filters[f.key], filters[f.key] ?? '')}`);
  return parts.length ? parts.join(' · ') : null;
}

/** 행 한 줄의 화면 말 — 값은 서버 그대로, 코드는 용어집 말로. */
export interface SetupRowView {
  key: string;
  name: string;
  code: string | null;
  setup: string;
  timing: string;
  kind: string;
  bucket: string;
  levels: string;
  dist: string;
  rank: string;
  runner: string | null;
  /** 러너 관문 결과의 짧은 말(제외 · 통과 · 판정 없음) — 결과가 없으면 null(까닭은 `excludedTip`). */
  gate: string | null;
  /** 러너 적격 표지의 첫째(적격이 아니면) — 짧은 말, 문장은 `excludedTip`. 관문 줄과 같은 말이면 null. */
  excluded: string | null;
  /** 러너 칸 첫 줄 — 러너를 막는 표지가 먼저, 관문 결과는 그 뒤(통과면 '종목' 단위라고). 둘 다 없으면 null. */
  gateLine: string | null;
  excludedTip: string | null;
  /** 러너 시나리오 E/X/H(서버 문자열을 자리 구분만) — 검색식과 다른 칸은 `differs`. 러너 후보가 없으면 null. */
  runnerLevels: { tag: 'E' | 'X' | 'H'; text: string; scan: string; differs: boolean }[] | null;
  /** 러너 가격이 없는 까닭. */
  runnerLevelsBlank: string | null;
}

const price = (v: string | null) => {
  if (v === null) return '—';
  const n = Number(v);
  // 1 이상은 소수 둘째 자리까지, 1 미만은 넷째 자리까지(2026-10-11 대표님 승인 표시 자릿수 — 값은 서버 그대로).
  return Number.isFinite(n) ? new Intl.NumberFormat('ko-KR', { maximumFractionDigits: Math.abs(n) >= 1 ? 2 : 4 }).format(n) : v;
};

export function rowView(r: SetupScreenRow): SetupRowView {
  const gate = gateNote(r.runner_gate, null).short;
  const ex = excludedLabel(r.eligibility, r.runner_gate, 'setupEligibilityShort');
  return {
    key: `${r.instrument_id}:${setupKey(r.setup, r.timing)}`,
    name: r.name ?? r.symbol ?? r.instrument_id,
    code: r.symbol,
    setup: say('setup', r.setup, r.setup),
    timing: say('setupTiming', r.timing, r.timing),
    kind: [r.archetype ? say('setupArchetype', r.archetype, r.archetype) : null, r.playbook ? say('setupPlaybook', r.playbook, r.playbook) : null]
      .filter(Boolean)
      .join(' · ') || '—',
    bucket: r.bucket ? say('setupBucket', r.bucket, r.bucket) : '—',
    levels: `${price(r.entry)} / ${price(r.invalidation)} / ${price(r.hard_stop)}`,
    dist: r.entry_dist_atr === null ? '—' : `${new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 2 }).format(r.entry_dist_atr)} ATR`,
    rank: r.capital_rank === null ? '—' : String(r.capital_rank),
    runner: r.runner ? (r.runner.entry_state ? say('entryState', r.runner.entry_state, r.runner.entry_state) : '러너 후보') : null,
    gate,
    excluded: ex === gate ? null : ex,
    // 막는 표지가 있으면 그것이 먼저 — '통과'가 앞에 오면 봇이 산다고 읽힌다(02 제안 10-13). 관문 통과는 종목 단위다.
    gateLine: ex && ex !== gate ? [ex, gate && r.runner_gate?.status === 'ADMITTED' ? `${gate}(종목)` : gate].filter(Boolean).join(' · ') : gate,
    excludedTip: eligibilityText(r.eligibility, r.eligibility_blank_reason, r.runner_gate, r.runner_gate_blank_reason),
    runnerLevels: runnerLevels(r.runner, r)?.map((l) => ({ tag: l.tag, text: price(l.runner), scan: price(l.scan === null ? null : String(l.scan)), differs: l.differs })) ?? null,
    runnerLevelsBlank: levelsBlankText(r.runner),
  };
}

/** 행 → 종목분석 차트 탭(그 셋업 강조는 `setupFocus` 가 넘긴다 — 앱 안 이동은 주소의 쿼리를 싣지 않는다). 코드가 없으면 갈 곳이 없다. */
export function analysisHref(market: string, r: SetupScreenRow): string | null {
  return r.symbol ? `/analysis/${market}/${encodeURIComponent(r.symbol)}/chart` : null;
}

/** 러너 후보 → 그 후보의 서랍(P-02 — 후보 탭 러너 발굴과 같은 카드, 후보 id 로 열려 스캔 목록·시장과 무관). 러너 후보가 없으면 null. */
export function runnerTarget(r: SetupScreenRow): Extract<OverlayContent, { type: 'runtimeCandidate' }> | null {
  return r.runner ? { type: 'runtimeCandidate', id: r.runner.candidate_id } : null;
}
