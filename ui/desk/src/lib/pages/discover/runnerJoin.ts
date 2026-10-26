/**
 * 러너 열린 후보 두 출처를 한 목록으로 — `runnerRows.svelte.ts` 가 쓴다(셸 서랍도 불러서 무거운 화면 모듈을 끌어오지 않게 따로 둔다).
 */
import type { RunnerCandidateRow } from '../../data/runtime';

/**
 * 러너 열린 후보 전부(`ui.runner_rows.v1` 쪽 합본 — 1분마다 다시 받음)에 주제(`ui.discover.v1` — 최근 200건, 틱마다 옴)를 얹는다:
 * 같은 후보는 주제 행(더 새것), 합본 뒤 새로 열린 후보는 앞에(러너 순서 = 발견 늦은 순). 합본이 없으면 주제 행 그대로.
 */
export function joinRunnerRows(
  full: readonly RunnerCandidateRow[] | null,
  fresh: readonly RunnerCandidateRow[] | null,
): readonly RunnerCandidateRow[] | null {
  if (full === null) return fresh;
  if (fresh === null) return full;
  const freshById = new Map(fresh.map((r) => [r.candidate_id, r] as const));
  const inFull = new Set(full.map((r) => r.candidate_id));
  const added = fresh.filter((r) => !inFull.has(r.candidate_id));
  return [...added, ...full.map((r) => freshById.get(r.candidate_id) ?? r)];
}
