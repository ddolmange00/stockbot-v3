/**
 * 자동매매 › 수익 'AI 관문 성과'(DESK-1101 §4-9 · §5-6, RUN P1-9) 화면 말 — 순수 함수. 원천 = `ui.ai_measure.v1`(서버 값 그대로):
 * 묶음별 수 · 평균 · 비율 · 표본 상태는 서버가 셌고, 여기서는 기간 하나를 고르고 글자(부호 · 단위 · 사유)로 옮길 뿐이다 — 평균 · 비율 ·
 * 등급을 새로 만들지 않는다(AGENTS §3).
 */
import type { AiGroupCell, AiHorizon, AiMeasureData, AiOutcomeGroup, AiSample, AiScenarioStats } from '../../data/aiGateOutcome';
import { kstHm } from '../../format';
import { say } from '../../glossary';

export type Tone = 'up' | 'down' | null;

/** 칸 하나 — 글자(없으면 null) · 비어 있는 사유 · 방향. */
export interface Cell {
  text: string | null;
  why: string | null;
  tone: Tone;
}

/** 표 한 줄 — 측정 이름 · 묶음(최종 후보 · 관심 · 제외) 칸. */
export interface Line {
  key: string;
  label: string;
  cells: Cell[];
}

const MINUS = '−';

/** 부호 붙은 % — `+1.84%` · `−0.52%`. */
export function signedPct(v: number | null, unit = '%', digits = 2): string | null {
  if (v === null) return null;
  const t = Math.abs(v).toFixed(digits);
  return `${v > 0 ? '+' : v < 0 ? MINUS : ''}${t}${unit}`;
}

/** 비율 → % — 0.31 → `31%`. */
export function ratePct(v: number | null): string | null {
  return v === null ? null : `${Math.round(v * 100)}%`;
}

/** R — `+0.21R`. */
export function rText(v: number | null): string | null {
  return signedPct(v, 'R', 2);
}

const tone = (v: number | null): Tone => (v === null || v === 0 ? null : v > 0 ? 'up' : 'down');

/** 묶음 이름(용어집 `aiGrade`). */
export function groupLabel(g: AiOutcomeGroup): string {
  return say('aiGrade', g);
}

/** 표본 상태 말 — 넉넉하면 없음. */
export function sampleWord(s: AiSample): string | null {
  return s === 'SMALL' ? '표본 적음' : s === 'NONE' ? '표본 없음' : null;
}

/** 재지 못한 관측의 상태 말. */
const MISS_WORD: Readonly<Record<string, string>> = {
  PENDING: '창 진행 중',
  NO_SESSION: '세션 아님',
  BAR_MISSING: '일봉 없음',
  PRICE_BREAK: '가격 단절(기업행위)',
  NO_REVIEW: '검수 저장본 없음',
  NO_SCENARIO: '시나리오 좌표 없음',
};

/** 검수 없이 규칙대로 간 원인 말(`ai_selection.v1` 빠진 행 원인). */
const CAUSE_WORD: Readonly<Record<string, string>> = {
  AI_TIMEOUT: '시간 초과',
  AI_CHECK_FAILED: '검사 실패',
  AI_BUDGET_EXHAUSTED: '비용 한도',
  AI_REFUSED: '모델 거절',
  AI_API_ERROR: 'API 오류',
  AI_NOT_CONFIGURED: '키 · 설정 없음',
  AI_BUNDLE_FAILED: '묶음 만들기 실패',
};

/** 배치가 AI 최종을 관심으로 낮춘 원인(서버 `head.demoted` 키). */
const DEMOTION_WORD: Readonly<Record<string, string>> = {
  AI_ADJUST_INVALID: 'AI 조정이 검사를 못 넘음',
};

/** `{PENDING: 41, BAR_MISSING: 2}` → `창 진행 중 41 · 일봉 없음 2`(서버 수 그대로, 모르는 코드는 원문). */
export function countsText(counts: Readonly<Record<string, number>>, words: Readonly<Record<string, string>> = MISS_WORD): string | null {
  const parts = Object.entries(counts)
    .filter(([, n]) => n > 0)
    .map(([k, n]) => `${words[k] ?? k} ${n}`);
  return parts.length ? parts.join(' · ') : null;
}

/** 기간 고르기 칸 — 서버가 잰 기간 그대로. */
export function horizonOptions(d: AiMeasureData): { id: string; label: string }[] {
  return d.horizons_measured.map((h) => ({ id: String(h), label: `${h}세션` }));
}

/** 고른 기간(없으면 첫 기간). */
export function horizonOf(d: AiMeasureData, h: number): AiHorizon | null {
  return d.horizons?.find((x) => x.horizon === h) ?? d.horizons?.[0] ?? null;
}

function numCell(v: number | null, why: string | null | undefined, fmt: (v: number | null) => string | null, signed = true): Cell {
  return { text: fmt(v), why: v === null ? (why ?? null) : null, tone: signed ? tone(v) : null };
}

function sampleCell(c: AiGroupCell): Cell {
  if (c.n === 0) return { text: null, why: countsText(c.not_measured) ?? '측정된 관측 없음', tone: null };
  const word = sampleWord(c.sample);
  return { text: `${c.n}건 · ${c.sessions}세션${word ? ` · ${word}` : ''}`, why: null, tone: null };
}

function scenarioRate(s: AiScenarioStats, key: 'stop_rate' | 'target_rate' | 'fill_rate'): Cell {
  const v = s[key];
  if (v === null) return { text: null, why: s.why[key] ?? null, tone: null };
  const of = key === 'fill_rate' ? s.n : s.filled;
  return { text: `${ratePct(v)} (${of}건 중)`, why: null, tone: null };
}

/** 기간 하나의 표(측정 × 최종 후보 · 관심 · 제외). */
export function measureLines(h: AiHorizon): Line[] {
  const g = h.groups;
  const row = (key: string, label: string, f: (c: AiGroupCell) => Cell): Line => ({ key, label, cells: g.map(f) });
  return [
    row('n', '표본', sampleCell),
    row('excess_mean', '초과수익 평균', (c) => numCell(c.excess_mean, c.why.excess_mean, signedPct)),
    row('excess_median', '초과수익 중앙값', (c) => numCell(c.excess_median, c.why.excess_median, signedPct)),
    row('ret_mean', '수익 평균', (c) => numCell(c.ret_mean, c.why.ret_mean, signedPct)),
    row('stop_rate', '손절률', (c) => scenarioRate(c.scenario, 'stop_rate')),
    row('target_rate', '목표 도달', (c) => scenarioRate(c.scenario, 'target_rate')),
    row('fill_rate', '진입가 도달', (c) => scenarioRate(c.scenario, 'fill_rate')),
    row('exit_r_mean', '평균 R', (c) => numCell(c.scenario.exit_r_mean, c.scenario.why.exit_r_mean, rText)),
    row('mfe_pct_mean', '최대 유리 폭 평균', (c) => numCell(c.mfe_pct_mean, c.why.mfe_pct_mean, signedPct)),
    row('mae_pct_mean', '최대 불리 폭 평균', (c) => numCell(c.mae_pct_mean, c.why.mae_pct_mean, signedPct)),
    row('cost_mean', '왕복 비용 평균', (c) => numCell(c.cost_mean, c.why.cost_mean, (v) => (v === null ? null : `${v.toFixed(2)}%`), false)),
  ];
}

/** 최종 후보 − 관심 · 제외(평균 초과수익, %p). */
export function contrastCell(h: AiHorizon): Cell {
  return numCell(h.final_minus_rest, h.final_minus_rest_blank_reason, (v) => signedPct(v, '%p'));
}

/** 반사실 표 — 원래 시나리오 · AI 조정(같은 관측). */
export function counterfactualLines(h: AiHorizon): Line[] {
  const { before, after } = h.counterfactual;
  const both = (f: (s: AiScenarioStats) => Cell) => [f(before), f(after)];
  return [
    { key: 'fill_rate', label: '진입가 도달', cells: both((s) => scenarioRate(s, 'fill_rate')) },
    { key: 'stop_rate', label: '손절률', cells: both((s) => scenarioRate(s, 'stop_rate')) },
    { key: 'target_rate', label: '목표 도달', cells: both((s) => scenarioRate(s, 'target_rate')) },
    { key: 'exit_r_mean', label: '평균 R', cells: both((s) => numCell(s.exit_r_mean, s.why.exit_r_mean, rText)) },
  ];
}

/** 반사실 머리 — `13건 · 5세션 · 표본 적음`, 없으면 null. */
export function counterfactualHead(h: AiHorizon): string | null {
  const cf = h.counterfactual;
  if (cf.n === 0) return null;
  const word = sampleWord(cf.sample);
  return `${cf.n}건 · ${cf.sessions}세션${word ? ` · ${word}` : ''}`;
}

/** 머리 한 줄 — 측정 시각 · 판정 수 · 세션 범위 · 일봉이 닿은 날 · 기준 지수 · 비용 전. */
export function headLine(d: AiMeasureData, now: number): string[] {
  const parts: string[] = [];
  if (d.computed_at) parts.push(`측정 ${kstHm(d.computed_at, now)}`);
  const h = d.head;
  if (h) {
    parts.push(`판정 ${h.verdicts}건`);
    if (h.first_session && h.latest_session) parts.push(`세션 ${h.sessions}개(${h.first_session.slice(5)}–${h.latest_session.slice(5)})`);
    if (h.last_session) parts.push(`일봉 ${h.last_session.slice(5)}까지`);
    parts.push(`${h.benchmark} 대비`);
  }
  if (d.returns_basis === 'GROSS_BEFORE_COSTS') parts.push('세션 시가 기준 · 비용 전');
  return parts;
}

/** 배치가 AI 최종을 관심으로 낮춘 판정 한 줄(원인별, 서버 수) — 낮춘 판정은 관심으로 잰다. 없으면 null. */
export function demotedLine(d: AiMeasureData): string | null {
  const h = d.head;
  if (!h) return null;
  const total = Object.values(h.demoted).reduce((a, b) => a + b, 0);
  const cause = countsText(h.demoted, DEMOTION_WORD);
  return total > 0 && cause ? `AI 최종을 관심으로 낮춘 판정 ${total}건(${cause}) — 관심으로 잼` : null;
}

/** 재지 않은 것 한 줄 — 시가 뒤 판정 · 검수 없이 규칙대로(원인) · 읽지 못한 파일 · 저장소. */
export function exclusionsLine(d: AiMeasureData): string | null {
  const h = d.head;
  if (!h) return null;
  const parts: string[] = [];
  if (h.decided_after_open > 0) parts.push(`시가 뒤 판정 ${h.decided_after_open}건 뺌`);
  const cause = countsText(h.not_reviewed, CAUSE_WORD);
  if (cause) parts.push(`검수 없이 규칙대로 ${Object.values(h.not_reviewed).reduce((a, b) => a + b, 0)}건(${cause})`);
  if (h.files_unreadable.length) parts.push(`읽지 못한 판정 파일 ${h.files_unreadable.length}개`);
  if (h.store !== 'OK') parts.push(h.store === 'MISSING' ? '검수 저장소 없음 — 시나리오 측정 없음' : `검수 저장소를 읽지 못함${h.store_detail ? ` — ${h.store_detail}` : ''}`);
  else if (h.reviews_unread > 0) parts.push(`검수 저장본 없는 판정 ${h.reviews_unread}건`);
  return parts.length ? parts.join(' · ') : null;
}
