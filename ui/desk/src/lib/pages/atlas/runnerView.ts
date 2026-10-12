/**
 * 러너 섹터 단면(runtime.sqlite 세대 17)의 글자 — 서버 값 그대로, 기준 세션·계산 시각을 값 옆에 붙인다
 * (오래된 스냅숏이 지금 값처럼 읽히지 않게). 없으면 서버 이유 그대로.
 */
import { NO_REASON, reasonText } from '../../blank';
import type { RsRunner, RsRunnerMember, RunnerSectorRow } from '../../data/atlas';
import { kstShort } from '../analysis/view';

const WORD: Record<string, string> = { KR: '국장', US: '미장' };

/** RS %p — 부호를 붙여 소수 첫째 자리(서버 값). */
export function rsText(v: number): string {
  return `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(1)}%p`;
}

/** 기준 세션을 정한 방법(서버 basis) — 화면 말. */
export function basisText(basis: RsRunner['basis']): string {
  return basis === 'BENCHMARK_SESSION' ? '벤치마크 최신 일봉' : basis === 'GRADE_LAST_HELD' ? '등급이 마지막으로 읽은 단면' : '—';
}

/** 값의 시점 — "기준 세션 2026-09-25 · 계산 09.25 16:30". */
export function asOfText(b: { as_of: string | null; computed_at: string | null }): string {
  return `기준 세션 ${b.as_of ?? '—'} · 계산 ${kstShort(b.computed_at) ?? '—'}`;
}

/** 순위 섹터의 띠 — 선도·후행(둘 다 아니면 빈칸). */
export function bandText(r: Pick<RunnerSectorRow, 'is_leading' | 'is_lagging'>): string {
  return r.is_leading ? '선도' : r.is_lagging ? '후행' : '';
}

/** 단면 머리 한 줄 — 시점·크기, 만들지 못했으면 러너의 이유, 없으면 서버 이유. */
export function sectionHead(b: RsRunner): string {
  const market = WORD[b.market ?? ''] ?? b.market ?? '';
  if (b.status !== 'READY') return `${market} 러너 섹터 단면 — 없음: ${reasonText(b.blank_reason, b.status)}`;
  const basis = `기준 = ${basisText(b.basis)}`;
  if (b.section === 'NO_MAP') return `${market} 러너 섹터 단면 — 만들지 못함: ${b.why ?? NO_REASON} (${asOfText(b)} · ${basis})`;
  return `${market} 러너 섹터 단면 — ${asOfText(b)} · ${basis} · 구성 ${b.members ?? '—'} / 기준 세션 일봉 ${b.with_bar ?? '—'} / 유니버스 ${b.universe ?? '—'}`;
}

/** 종목의 러너 섹터 한 줄. */
export function memberText(m: RsRunnerMember): string {
  if (m.status !== 'READY') return `러너 섹터 — 없음: ${reasonText(m.blank_reason, m.status)}`;
  const when = asOfText(m);
  const r = m.reading;
  if (!r) return `러너 섹터 — ${m.blank_reason ?? '읽기 없음'} (${when})`;
  if (r.state === 'UNRANKED') return `러너 섹터 ${m.sector ?? '—'} — 순위 없음: ${r.why} (${when})`;
  const band = bandText(r);
  const pct = r.pctile === null ? '' : ` · 백분위 ${r.pctile.toFixed(0)}`;
  return `러너 섹터 ${m.sector ?? '—'} — ${r.rank}/${r.n_sectors}위 · RS ${rsText(r.rs_pct)}${pct}${band ? ` · ${band}` : ''} (${when})`;
}
