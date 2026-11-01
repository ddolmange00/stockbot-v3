/**
 * 꿀종목 표(`ui.screener.v1` `markets.<M>.discover`, honey.2026-10-26.1)의 순수 함수 — 상태 · 꼬리표 거르기 · 근거 칸 · 상태 칸 글자.
 * 값을 만들지 않는다: 점수 · 등급 · 상태 · 꼬리표 · 편입 날 수는 서버 값을 옮기고, 거르기는 서버 행을 빼기만 한다(서버 순서 그대로 —
 * 후보 · 보유 · 셋업 있음·등급 미달 · 셋업 대기, 그 안에서 점수 높은 순).
 */
import type { DiscoverRow, HoneyItem, HoneyStatus, HoneyTag } from '../../data/discover';
import { NO_REASON } from '../../blank';
import { say, term } from '../../glossary';

/** 회사 항목 → 칸 이름(정민님 10-26 꿀종목 = 이익 · 현금·저평가 · 공시). 사전 `storyItem` 의 긴 이름은 칸 머리 툴팁. */
export const HONEY_ITEM_LABEL: Record<string, string> = {
  earn_growth: '이익 성장',
  quality: '현금·저평가',
  catalyst_filing: '촉매 공시',
  insider_treasury: '자사주·내부자',
  adverse_clear: '악재 없음',
  earn_surprise: '실적 서프라이즈',
};

/** 칸 순서 — 국장 5칸, 미장은 서프라이즈가 맨 뒤에 붙는다(국장 칸 자리가 밀리지 않게). 모르는 항목은 뒤에 처음 나온 순. */
const ITEM_ORDER = Object.keys(HONEY_ITEM_LABEL);

export function itemLabel(id: string): string {
  return HONEY_ITEM_LABEL[id] ?? say('storyItem', id, id);
}

/** 표의 항목 칸 — 행들이 실은 항목 id(서버가 그 시장 판정에 쓴 것만, 화면이 항목을 지어 붙이지 않는다). */
export function itemColumns(rows: readonly DiscoverRow[]): string[] {
  const seen = new Set<string>();
  for (const r of rows) for (const it of r.items) seen.add(it.id);
  const known = ITEM_ORDER.filter((id) => seen.has(id));
  return [...known, ...[...seen].filter((id) => !ITEM_ORDER.includes(id))];
}

/** 0..1 값 두 자리(내림 — 0.749 를 0.75 로 올려 등급 경계를 넘어 보이게 하지 않는다). */
export function unitText(x: number | null): string {
  return x === null ? '—' : (Math.floor(x * 100 + 1e-9) / 100).toFixed(2);
}

/** 비율 → 백분율(내림, 정수). */
export function shareText(x: number | null): string {
  return x === null ? '—' : `${Math.floor(x * 100 + 1e-9)}%`;
}

/** 항목 칸 — 아는 항목은 f, 모르는 항목은 원인의 말(사전 `storyCause`), 행에 그 항목이 없으면 서버가 보내지 않았다고. */
export function itemCell(row: DiscoverRow, id: string): { text: string; known: boolean; tip: string | null } {
  const it: HoneyItem | undefined = row.items.find((x) => x.id === id);
  if (it === undefined) return { text: '—', known: false, tip: NO_REASON };
  if (it.f !== null) return { text: it.word ?? unitText(it.f), known: true, tip: `${say('storyItem', id, itemLabel(id))} ${unitText(it.f)}` };
  return { text: causeText(it.cause), known: false, tip: `${itemLabel(id)} — 값 없음 · ${causeText(it.cause)}` };
}

/**
 * 열 전체가 같은 원인으로 모르는 값이면 그 원인 말(열 머리에 한 번 — 2026-11-02 화면 점검: "원천이 기간 안에서 시작 — 기간 부족"이
 * 3열 × 6행 되풀이), 아니면 null(칸마다 그대로). 행이 없거나 아는 값이 하나라도 있으면 null.
 */
export function columnCause(rows: readonly DiscoverRow[], id: string): string | null {
  if (rows.length === 0) return null;
  let cause: string | null | undefined;
  for (const r of rows) {
    const it = r.items.find((x) => x.id === id);
    if (it === undefined || it.f !== null || it.cause === null) return null;
    if (cause === undefined) cause = it.cause;
    else if (cause !== it.cause) return null;
  }
  return cause === undefined || cause === null ? null : causeText(cause);
}

/** 모르는 항목의 원인 코드 → 말(사전 `storyCause` · 사전에 없으면 사전 규칙대로 "설명이 아직 없는 값", 코드는 콘솔에). */
export function causeText(code: string | null): string {
  return code === null ? NO_REASON : say('storyCause', code);
}

/** 상태 → 거름 칩 · 칸 글자. */
export const STATUS_LABEL: Record<HoneyStatus, string> = {
  CANDIDATE: '후보',
  HELD: '보유',
  SETUP_BELOW: '셋업 있음·등급 미달',
  WAITING: '셋업 대기',
};

/** 꼬리표 → 글자(S2 측정 셋업 표지). */
export const TAG_LABEL: Record<HoneyTag, string> = { cheap: '싸다', pullback: '눌림 대기', near_high: '고점 근접' };

/** 행의 꼬리표 — true 만(false · null 은 표지 없음, 모름을 칩으로 늘어놓지 않는다). */
export function rowTags(row: DiscoverRow): HoneyTag[] {
  return (Object.keys(TAG_LABEL) as HoneyTag[]).filter((k) => row.tags[k] === true);
}

/** 가격 위치 두 값(서버 값 그대로) — 200일선 대비 · 252봉 최고 종가 대비. 없으면 서버 사유. */
export function priceFacts(row: DiscoverRow): { ext200: string; offHigh: string; tip: string | null } {
  const why = [row.reasons.ext200_pct, row.reasons.off_high_pct].filter((v): v is string => !!v);
  return {
    ext200: `200일선 ${signedPct(row.ext200_pct)}`,
    offHigh: `고점 ${signedPct(row.off_high_pct)}`,
    tip: ['200일선 = (종가 ÷ 200일 평균 − 1) · 고점 = 최근 252봉 최고 종가 대비', ...new Set(why)].join('\n'),
  };
}

/** 꼬리표 칩 툴팁 — 그 표지를 낸 가격 위치(서버 값). 싸다 = 현금 품질 · 이익 수익률 조건도 함께(생산자 정의는 서버 규칙). */
export function tagTip(row: DiscoverRow, tag: HoneyTag): string {
  const f = priceFacts(row);
  if (tag === 'pullback') return `눌림 대기 · 200일선 위 상승 추세 · ${f.ext200}`;
  if (tag === 'near_high') return `고점 근접 · ${f.offHigh}`;
  return `싸다 · 이익 · 영업현금흐름 흑자 · 이익 수익률 높음 · ${f.offHigh}`;
}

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

/**
 * 상태 칸 — 후보 = "후보 A · 셋업", 셋업 있음·등급 미달 = 그 아래에 카드 등급 · 셋업, 보유 · 셋업 대기 = 글자만. 툴팁 = 전략 이름 버전.
 * 등급 · 셋업은 러너 카드 값(화면이 정하지 않음).
 */
export function statusCell(row: DiscoverRow): { text: string; sub: string | null; tip: string | null } {
  const setup = setupWord(row.setup);
  const tip = strategyWord(row.strategy);
  const card = [row.card_grade, setup].filter((v): v is string => v !== null);
  if (row.status === 'CANDIDATE') {
    const head = row.card_grade === null ? STATUS_LABEL.CANDIDATE : `${STATUS_LABEL.CANDIDATE} ${row.card_grade}`;
    return { text: setup === null ? head : `${head} · ${setup}`, sub: null, tip };
  }
  if (row.status === 'SETUP_BELOW') return { text: STATUS_LABEL.SETUP_BELOW, sub: card.length ? card.join(' · ') : null, tip };
  if (row.status === null) return { text: row.reasons.status ?? NO_REASON, sub: null, tip };
  return { text: STATUS_LABEL[row.status], sub: null, tip };
}

/** 폰 거름 칩의 짧은 이름(한 줄에 다섯 칩 — 칸 글자는 `STATUS_LABEL` 그대로). */
export const STATUS_SHORT: Record<HoneyStatus, string> = {
  CANDIDATE: '후보',
  HELD: '보유',
  SETUP_BELOW: '셋업 미달',
  WAITING: '대기',
};

/** 폰 행 오른쪽 큰 숫자 — "S 0.85"(등급이 없으면 "등급 — 0.85", 사유는 시트). */
export function scoreWord(row: DiscoverRow): string {
  return `${row.grade ?? '등급 —'} ${unitText(row.score)}`;
}

/**
 * 폰 행의 회색 한 줄(지금 상태 — 꿀종목 폰 시안 A): 후보 = "오늘 후보 A · 셋업"(오늘 할 일), 보유 = "보유 중", 셋업 있음·등급 미달 =
 * "셋업 있음 · 등급 C · 셋업", 셋업 대기 = "셋업 대기 · 꼬리표"(기다리는 까닭). 값은 러너 카드 · 서버 꼬리표 그대로 — 문장을 지어 내지 않는다.
 */
export function phoneLine(row: DiscoverRow): { text: string; accent: boolean } {
  const setup = setupWord(row.setup);
  if (row.status === 'CANDIDATE') return { text: `오늘 ${statusCell(row).text}`, accent: true };
  if (row.status === 'HELD') return { text: '보유 중', accent: false };
  if (row.status === 'SETUP_BELOW') {
    const card = [row.card_grade === null ? null : `등급 ${row.card_grade}`, setup].filter((v): v is string => v !== null);
    return { text: card.length ? `셋업 있음 · ${card.join(' · ')}` : STATUS_LABEL.SETUP_BELOW, accent: false };
  }
  if (row.status === 'WAITING') return { text: [STATUS_LABEL.WAITING, ...rowTags(row).map((t) => TAG_LABEL[t])].join(' · '), accent: false };
  return { text: row.reasons.status ?? NO_REASON, accent: false };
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
 * 묶음 안 회색 줄 — 상태 말은 묶음 머리가 하므로 줄마다 되풀이하지 않고 그 밖의 것만: 후보 · 등급 미달 = 카드 등급 · 셋업, 보유 · 셋업 대기 =
 * 업종 · 꼬리표(한 자리에 업종과 꼬리표가 번갈아 서지 않게 늘 같은 순서), 상태 없는 행 = 서버 사유. 값은 러너 카드 · 서버 꼬리표 그대로.
 */
export function phoneGroupLine(row: DiscoverRow): string | null {
  if (row.status === null) return row.reasons.status ?? NO_REASON;
  if (row.status === 'CANDIDATE' || row.status === 'SETUP_BELOW') {
    const card = [row.card_grade === null ? null : `등급 ${row.card_grade}`, setupWord(row.setup)].filter((v): v is string => v !== null);
    if (card.length) return card.join(' · ');
  }
  const parts = [row.sector, ...rowTags(row).map((t) => TAG_LABEL[t])].filter((v): v is string => v !== null);
  return parts.length ? parts.join(' · ') : null;
}

/** 거르기: 상태 · 꼬리표(`all` = 거르지 않음) — 서버 순서 그대로 빼기만. */
export function rowsOf(rows: readonly DiscoverRow[], status: HoneyStatus | 'all', tag: HoneyTag | 'all'): DiscoverRow[] {
  return rows.filter((r) => (status === 'all' || r.status === status) && (tag === 'all' || r.tags[tag] === true));
}

/** 부호 붙은 백분율 한 자리(−12.3% · +4.1%). */
export function signedPct(x: number | null): string {
  if (x === null) return '—';
  const v = Math.round(x * 10) / 10;
  return `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(1)}%`;
}

/** 편입 칸 — "편입 5일째" + 시작일. 날 수를 화면이 세지 않는다(서버 `days`). */
export function sinceCell(row: DiscoverRow): { text: string; sub: string | null } {
  return {
    text: row.days === null ? '—' : `편입 ${row.days}일째`,
    sub: row.since === null ? null : `${dateWord(row.since)}부터`,
  };
}

/** 날짜 한 칸 — `2026-10-23` · `20261023` → 올해면 `10.23`, 아니면 `2025.10.23`(원문이 날짜가 아니면 그대로). */
export function dateWord(d: string | null, year: number = new Date().getFullYear()): string {
  if (!d) return '—';
  const m = /^(\d{4})-?(\d{2})-?(\d{2})$/.exec(d);
  if (!m) return d;
  return Number(m[1]) === year ? `${m[2]}.${m[3]}` : `${m[1]}.${m[2]}.${m[3]}`;
}
