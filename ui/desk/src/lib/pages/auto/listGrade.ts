/**
 * 러너 목록 카드의 등급(`ui.lists.v1` 워치 · 후보 행의 `grade` — 세대 29부터 러너 일일 후보 기록 `candidate_day` 의 카드,
 * `score_basis = CANDIDATE_DAY`; C·D 카드는 행이 없어 등급 칸이 서버 사유와 함께 빈다). 자동매매 대기 표 · 셋업 보드 · 후보 서랍이 같은 후보 id 로 이 행을 찾아 등급 글자만 옮긴다 — 등급을 새로
 * 매기지 않는다. 자본 결정 카드(`ui.runtime_candidate.v1` `score_card`)는 자본 결정이 난 뒤에만 있어서, 진입 전 후보(10-20 미장 전부 —
 * 공시 보류로 자본 결정 전)는 이 목록 카드가 유일한 등급이다.
 */
import type { ListRow, ListsData } from '../../data/lists';
import { say } from '../../glossary';
import { GRADE_MEANING } from './scoreCard';

export interface ListGradeCell {
  /** 서버 등급 글자 — 없으면 '—'. */
  text: string;
  grade: string | null;
  tip: string | null;
}

const BASIS: Record<string, string> = {
  CANDIDATE_DAY: '러너 일일 후보 기록의 카드 — 그 세션에 A·B 로 매긴 카드(같은 등급 안에서 점수가 움직여도 아침 값 유지)',
  PREVIEW: '미리보기 카드 — 트리거 전, 알려진 값으로만 매김',
  TRIGGER: '트리거 카드',
};

const ppm = (v: number | null) => (v === null ? null : `${Math.floor(v / 100) / 100}%`);

/** 이 후보의 목록 행(후보 블록 먼저 — 서버 계약은 한 블록에만). 목록을 못 읽었으면 null. */
export function listRowOf(lists: Pick<ListsData, 'watch' | 'candidate'> | null, candidateId: string): ListRow | null {
  if (!lists) return null;
  return lists.candidate.items?.find((r) => r.candidate_id === candidateId) ?? lists.watch.items?.find((r) => r.candidate_id === candidateId) ?? null;
}

/** 목록 카드의 출처 · 점수 줄(툴팁) — 값은 서버 그대로, 백분율 표기만. */
export function listCardTip(r: ListRow): string {
  const scores = [
    ['C', ppm(r.c_ppm), r.why.c_ppm],
    ['P', ppm(r.p_ppm), r.why.p_ppm],
    ['S', ppm(r.s_ppm), r.why.s_ppm],
  ]
    .map(([k, v, why]) => (v ? `${k} ${v}` : `${k} 없음${why ? `(${why})` : ''}`))
    .join(' · ');
  const book = r.playbook ? say('playbook', r.playbook, r.playbook) : null;
  return [`러너 목록(${r.list === 'CANDIDATE' ? '후보' : '워치'}) ${BASIS[r.score_basis] ?? r.score_basis}`, book, scores, GRADE_MEANING].filter(Boolean).join('\n');
}

/**
 * 등급 칸 — `lists` = 그 시장의 목록 응답(아직 없으면 null), `error` = 받지 못한 까닭.
 */
export function listGradeCell(lists: Pick<ListsData, 'watch' | 'candidate'> | null, error: string | null, candidateId: string): ListGradeCell {
  if (!lists) return { text: '—', grade: null, tip: error ? `러너 목록을 받지 못함 — ${error}` : '러너 목록 받는 중' };
  const row = listRowOf(lists, candidateId);
  if (row) return row.grade ? { text: row.grade, grade: row.grade, tip: listCardTip(row) } : { text: '—', grade: null, tip: row.why.grade ?? null };
  const unread = [lists.candidate, lists.watch].find((b) => b.items === null);
  if (unread) return { text: '—', grade: null, tip: unread.blank_reason };
  return { text: '—', grade: null, tip: '러너 목록(워치 · 후보) 밖 — 등급 카드는 목록 행에만 있음' };
}
