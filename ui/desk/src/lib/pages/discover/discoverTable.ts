/**
 * 꿀종목 표(`ui.screener.v1` `markets.<M>.discover` — 정민님 11-03 L-3: 종목 등급 S 가 나온 날을 쌓은 목록)의 순수 함수 — 상태 거르기 ·
 * 종목 등급 · S 누적 · 셋업(카드) · 진입선 거리 칸 글자. 값을 만들지 않는다: 등급 · 점수 · 상태 · 카드 · 거리 · 셋업 유무는 서버 값을
 * 옮기고, 거르기는 서버 행을 빼기만 한다(서버 순서 그대로 — 후보 · 보유 · 셋업 있음·등급 미달 · 셋업 대기, 그 안에서 지금 등급 · 마지막
 * S 날 · 점수 순).
 */
import type { DiscoverRow, HoneyStatus } from '../../data/discover';
import { NO_REASON } from '../../blank';
import { say, term } from '../../glossary';

/** 0..1 값 두 자리(내림 — 0.749 를 0.75 로 올려 등급 경계를 넘어 보이게 하지 않는다). */
export function unitText(x: number | null): string {
  return x === null ? '—' : (Math.floor(x * 100 + 1e-9) / 100).toFixed(2);
}

/** 비율 → 백분율(내림, 정수). */
export function shareText(x: number | null): string {
  return x === null ? '—' : `${Math.floor(x * 100 + 1e-9)}%`;
}

/** 진입선 거리(ATR 배수) 두 자리 — "0.36 ATR". */
export function atrText(x: number | null): string {
  return x === null ? '—' : `${x.toFixed(2)} ATR`;
}

/** 상태 → 거름 칩 · 칸 글자. */
export const STATUS_LABEL: Record<HoneyStatus, string> = {
  CANDIDATE: '후보',
  HELD: '보유',
  SETUP_BELOW: '셋업 있음·등급 미달',
  WAITING: '셋업 대기',
};

/** 셋업 코드 → 말 — 러너 카드의 셋업은 플레이북 코드(PB_PULL …), 아니면 셋업 사전(A1_52W_HIGH …). */
export function setupWord(code: string | null): string | null {
  if (code === null) return null;
  const p = term('playbook', code);
  if (p?.known) return p.text;
  const s = term('setup', code);
  if (s?.known) return s.text;
  return say('playbook', code);
}

/** 전략 `id@버전` → "이름 버전". */
export function strategyWord(strategy: string | null): string | null {
  if (strategy === null) return null;
  const at = strategy.indexOf('@');
  const id = at < 0 ? strategy : strategy.slice(0, at);
  const version = at < 0 ? '' : strategy.slice(at + 1);
  return `${say('strategy', id)}${version ? ` ${version}` : ''}`;
}

/** 종목 등급 칸 — "S 0.81"(등급이 없으면 "등급 — 0.81"), 아래 = 근거 범위, 옛 표 기록이면 표지(툴팁에 까닭). */
export function gradeCell(row: DiscoverRow, table: string | null): { text: string; sub: string; old: boolean; tip: string | null } {
  const old = row.grade_table !== null && table !== null && row.grade_table !== table;
  const tip = [
    row.grade === null ? `등급 — ${row.reasons.grade ?? NO_REASON}` : null,
    row.grade_day === null ? null : `${dateWord(row.grade_day)} 배치 기록`,
    old ? `옛 표(${row.grade_table}) 기록 — 지금 표 ${table} 기록이 아직 없음` : null,
  ].filter((v): v is string => v !== null);
  return { text: scoreWord(row), sub: `범위 ${shareText(row.coverage)}`, old, tip: tip.length ? tip.join('\n') : null };
}

/** S 누적 칸 — "S 3일" + 첫날~마지막 날(하루면 그날). 날 수를 화면이 세지 않는다(서버 `s_days`). */
export function sCell(row: DiscoverRow): { text: string; sub: string | null } {
  const span = row.s_first === null ? null : row.s_first === row.s_last || row.s_last === null ? dateWord(row.s_first) : `${dateWord(row.s_first)}~${dateWord(row.s_last)}`;
  return { text: row.s_days === null ? '—' : `S ${row.s_days}일`, sub: span };
}

/**
 * 셋업 칸 — 카드 A·B = "A 0.71" + 셋업 이름, C·D = 글자 + "점수 없음"(러너 일일 기록에 C·D 점수 없음), 카드 없이 셋업 없음 = '셋업 없음',
 * 러너 사실을 못 읽음 = 서버 사유. 툴팁 = 전략 이름 버전. 등급 · 점수 · 셋업은 러너 카드 값(화면이 정하지 않음).
 */
export function setupCell(row: DiscoverRow): { text: string; sub: string | null; tip: string | null } {
  const tip = strategyWord(row.strategy);
  if (row.status === null) return { text: row.reasons.status ?? NO_REASON, sub: null, tip: null };
  if (row.card_grade !== null) {
    if (row.card_score !== null) return { text: `${row.card_grade} ${unitText(row.card_score)}`, sub: setupWord(row.setup), tip };
    return { text: row.card_grade, sub: '점수 없음', tip: row.reasons.card_score ?? null };
  }
  if (row.live_setup === false) return { text: '셋업 없음', sub: null, tip: null };
  if (row.live_setup === true) return { text: '카드 없음', sub: '러너 후보는 있음', tip: row.reasons.card_grade ?? null };
  return { text: '—', sub: null, tip: row.reasons.live_setup ?? row.reasons.card_grade ?? NO_REASON };
}

/** 진입까지 칸 — 러너가 계산한 거리 + 그 전략, 셋업 없음, 아니면 '—'(사유 툴팁). */
export function entryCell(row: DiscoverRow): { text: string; sub: string | null; tip: string | null } {
  if (row.entry_atr !== null) return { text: atrText(row.entry_atr), sub: strategyWord(row.entry_strategy), tip: null };
  if (row.live_setup === false) return { text: '셋업 없음', sub: null, tip: null };
  return { text: '—', sub: null, tip: row.reasons.entry_atr ?? NO_REASON };
}

/** 상태 칸 — 상태 글자, 러너 사실을 못 읽으면 서버 사유. */
export function statusCell(row: DiscoverRow): { text: string; tip: string | null } {
  if (row.status === null) return { text: '—', tip: row.reasons.status ?? NO_REASON };
  return { text: STATUS_LABEL[row.status], tip: null };
}

/** 폰 거름 칩의 짧은 이름(한 줄에 다섯 칩 — 칸 글자는 `STATUS_LABEL` 그대로). */
export const STATUS_SHORT: Record<HoneyStatus, string> = {
  CANDIDATE: '후보',
  HELD: '보유',
  SETUP_BELOW: '셋업 미달',
  WAITING: '대기',
};

/** 폰 행 오른쪽 큰 숫자 · 표 등급 칸 — "S 0.81"(등급이 없으면 "등급 — 0.81", 사유는 툴팁 · 시트). */
export function scoreWord(row: DiscoverRow): string {
  return `${row.grade ?? '등급 —'} ${unitText(row.score)}`;
}

/** 셋업 한 덩이 말 — "셋업 A 0.71 · 이름" · "셋업 C" · "셋업 없음"(폰 줄 · 시트 머리). */
function setupPhrase(row: DiscoverRow): string | null {
  const c = setupCell(row);
  if (row.status === null) return null;
  if (row.card_grade !== null) return [`셋업 ${c.text}`, c.sub === '점수 없음' ? null : c.sub].filter((v): v is string => v !== null).join(' · ');
  return row.live_setup === false ? '셋업 없음' : null;
}

/**
 * 폰 행의 회색 한 줄(지금 상태): 후보 = "오늘 후보 · 셋업 A 0.71 · 이름 · 0.36 ATR"(오늘 할 일, 강조), 보유 = "보유 중 · 셋업 …",
 * 그 밖 = 셋업 말 · 진입 거리. 값은 러너 카드 · 서버 거리 그대로 — 문장을 지어 내지 않는다.
 */
export function phoneLine(row: DiscoverRow): { text: string; accent: boolean } {
  if (row.status === null) return { text: row.reasons.status ?? NO_REASON, accent: false };
  const entry = row.entry_atr === null ? null : atrText(row.entry_atr);
  const head = row.status === 'CANDIDATE' ? '오늘 후보' : row.status === 'HELD' ? '보유 중' : null;
  const parts = [head, setupPhrase(row), entry].filter((v): v is string => v !== null);
  return { text: parts.length ? parts.join(' · ') : STATUS_LABEL[row.status], accent: row.status === 'CANDIDATE' };
}

/** 폰 묶음 머리(10-27 폰 문법 — 상태 묶음 밑에 앞 몇 줄): 오늘 후보 → 보유 → 셋업 있음·등급 미달 → 셋업 대기, 상태 없는 행은 맨 뒤. */
export const HONEY_GROUP_ORDER = ['CANDIDATE', 'HELD', 'SETUP_BELOW', 'WAITING', 'NONE'] as const;
export type HoneyGroup = (typeof HONEY_GROUP_ORDER)[number];
export const honeyGroupOf = (row: DiscoverRow): HoneyGroup => row.status ?? 'NONE';
export const HONEY_GROUP_LABEL: Record<HoneyGroup, string> = {
  CANDIDATE: '오늘 후보',
  HELD: STATUS_LABEL.HELD,
  SETUP_BELOW: STATUS_LABEL.SETUP_BELOW,
  WAITING: STATUS_LABEL.WAITING,
  NONE: '상태 없음',
};

/**
 * 묶음 안 회색 줄 — 상태 말은 묶음 머리가 하므로 되풀이하지 않고 셋업 말 · 진입 거리 · S 누적만(늘 같은 순서), 상태 없는 행 = 서버 사유.
 */
export function phoneGroupLine(row: DiscoverRow): string | null {
  if (row.status === null) return row.reasons.status ?? NO_REASON;
  const parts = [setupPhrase(row), row.entry_atr === null ? null : atrText(row.entry_atr), sCell(row).text === '—' ? null : sCell(row).text].filter(
    (v): v is string => v !== null,
  );
  return parts.length ? parts.join(' · ') : null;
}

/** 거르기: 상태(`all` = 거르지 않음) — 서버 순서 그대로 빼기만. */
export function rowsOf(rows: readonly DiscoverRow[], status: HoneyStatus | 'all'): DiscoverRow[] {
  return rows.filter((r) => status === 'all' || r.status === status);
}

/** 날짜 한 칸 — `2026-10-23` · `20261023` → 올해면 `10.23`, 아니면 `2025.10.23`(원문이 날짜가 아니면 그대로). */
export function dateWord(d: string | null, year: number = new Date().getFullYear()): string {
  if (!d) return '—';
  const m = /^(\d{4})-?(\d{2})-?(\d{2})$/.exec(d);
  if (!m) return d;
  return Number(m[1]) === year ? `${m[2]}.${m[3]}` : `${m[1]}.${m[2]}.${m[3]}`;
}
