/**
 * AI 인사이트 화면의 말과 그림 좌표(시안 A, DESK-1101 P2-3) — 서버 값(`ui.ai_insight.v1`)을 화면 말로 옮기고 경로 그림의 좌표를 잡을 뿐,
 * 판단 · 가격 · 손익비를 만들지 않는다(AGENTS §3). 어휘 밖 코드는 원문 그대로 두고 `known: false` 로 표시한다.
 */
import type { AiInsight, InsightLevel } from '../../../data/aiInsight';
import { priceText } from '../view';

export interface Word {
  text: string;
  known: boolean;
}

function word(dict: Readonly<Record<string, string>>, code: string): Word {
  return Object.hasOwn(dict, code) ? { text: dict[code], known: true } : { text: code, known: false };
}

/** 지금 판단 — 큰 한 단어. */
const VERDICT: Readonly<Record<string, string>> = { BUY_NOW: '매수', WAIT: '기다림', AVOID: '피함' };
/** 지금 판단의 작은 말. */
const VERDICT_SUB: Readonly<Record<string, string>> = { BUY_NOW: '지금 사도 되는 자리', WAIT: '지금 사지 않음', AVOID: '사지 않음' };
const STANCE: Readonly<Record<string, string>> = { BUY_NOW: '지금 매수', WAIT: '기다림', SPLIT_BUY: '분할 매수', AVOID: '피함' };
const HORIZON: Readonly<Record<string, string>> = { INTRADAY: '단타', SWING: '스윙', POSITION: '중장기' };
const CONFIDENCE: Readonly<Record<string, string>> = { HIGH: '확신 높음', MEDIUM: '확신 중간', LOW: '확신 낮음' };
const AGREEMENT: Readonly<Record<string, string>> = { AGREE: '봇과 같은 판단', PARTIAL: '봇과 일부 다름', DISAGREE: '봇과 반대' };
const SLOT: Readonly<Record<string, string>> = { entry: '진입', invalidation: '무효', stop: '손절', target1: '목표 1', target2: '목표 2' };

export const verdictWord = (code: string): Word => word(VERDICT, code);
export const verdictSub = (code: string): Word => word(VERDICT_SUB, code);
export const stanceWord = (code: string): Word => word(STANCE, code);
export const horizonWord = (code: string): Word => word(HORIZON, code);
export const confidenceWord = (code: string): Word => word(CONFIDENCE, code);
export const agreementWord = (code: string): Word => word(AGREEMENT, code);
export const slotWord = (code: string): Word => word(SLOT, code);

/** 판단의 색 — 사는 쪽(빨강, 한국 관례 상승) · 기다림(본문 잉크) · 피함(흐림). */
export function stanceTone(code: string): 'buy' | 'wait' | 'avoid' {
  if (code === 'BUY_NOW' || code === 'SPLIT_BUY') return 'buy';
  if (code === 'AVOID') return 'avoid';
  return 'wait';
}

/** 레벨 가격 — 구간이면 "아래–위", 아니면 가격 하나. */
export function levelText(level: InsightLevel | null): string {
  if (level === null) return '—';
  if (level.band) return `${priceText(level.band[0])}–${priceText(level.band[1])}`;
  return priceText(level.price);
}

/** 레벨의 고른 가격 하나(구간이면 메뉴가 고른 끝) — 폰 한 줄처럼 좁은 자리. */
export function levelPrice(level: InsightLevel | null): string {
  return level === null ? '—' : priceText(level.price);
}

/** 손익비 "1 : 2.8". */
export function rewardRiskText(r: number | null): string {
  return r === null ? '—' : `1 : ${r.toFixed(1)}`;
}

/** 진행 단계(대기열 → 자료 묶기 → 작성 → 검사 → 완료) — 서버 요청 상태로 지금 단계를 고른다. 고쳐 쓰기는 검사 단계에 든다. */
export const STEPS = [
  { key: 'QUEUED', label: '대기열' },
  { key: 'BUNDLING', label: '자료 묶기' },
  { key: 'WRITING', label: '작성' },
  { key: 'CHECKING', label: '검사' },
  { key: 'DONE', label: '완료' },
] as const;

export function stepIndex(state: string): number {
  if (state === 'REWRITING') return 3;
  return STEPS.findIndex((s) => s.key === state);
}

/** 지금 단계의 한 줄 — 서버가 알려 준 대기 순번 · 자료 수만 쓴다. */
export function stepLine(state: string, position: number | null, facts: number | null): string {
  switch (state) {
    case 'QUEUED':
      return position !== null ? `대기 ${position}번째` : '대기 중';
    case 'BUNDLING':
      return '자료를 묶는 중';
    case 'WRITING':
      return facts !== null ? `자료 ${facts}개를 읽고 쓰는 중` : '자료를 읽고 쓰는 중';
    case 'CHECKING':
      return '숫자와 근거를 검사하는 중';
    case 'REWRITING':
      return '검사에 걸린 문장을 고쳐 쓰는 중';
    default:
      return state;
  }
}

/** 경로 그림 한 줄(레벨) — 색 = 목표(상승 빨강) · 손절·무효(하락 파랑) · 진입(잉크). */
export interface PathLine {
  y: number;
  labelY: number;
  label: string;
  tone: 'tp' | 'sl' | 'entry';
  price: number;
}

export interface PathModel {
  width: number;
  height: number;
  /** 종가 꺾은선 점("x,y …"). */
  closes: string;
  /** 지금(마지막 종가). */
  now: { x: number; y: number } | null;
  /** 지금 → 진입 → 목표 1(점선, 강조색). */
  plan: string | null;
  lines: PathLine[];
  /** 레벨 선이 끝나는 x(이름표는 그 오른쪽). */
  lineEnd: number;
}

const SLOT_TONE: Readonly<Record<string, PathLine['tone']>> = { entry: 'entry', invalidation: 'sl', stop: 'sl', target1: 'tp', target2: 'tp' };

/**
 * 시나리오 경로의 좌표: 분석 때 종가(왼쪽 절반) → 지금 점 → 시나리오 진입 → 목표 1(점선), 그리고 시나리오 레벨과 다른 관점의 손절 · 목표를
 * 가로 점선으로. 같은 가격은 한 줄, 이름표가 겹치면 아래로 민다. 가격 축은 종가와 모든 선을 담는다.
 */
export function pathModel(ins: AiInsight, width: number, height: number, labelWidth = 150): PathModel {
  const closes = ins.path.closes.map(([, c]) => c).filter((c) => Number.isFinite(c) && c > 0);
  const raw: { price: number; label: string; tone: PathLine['tone'] }[] = [];
  const horizonOfScenario = ins.scenario ? horizonWord(ins.scenario.horizon).text : '';
  for (const l of ins.scenario?.levels ?? []) {
    const price = Number(l.level.price);
    if (Number.isFinite(price)) raw.push({ price, label: `${horizonOfScenario} ${slotWord(l.slot).text}`, tone: SLOT_TONE[l.slot] ?? 'entry' });
  }
  for (const v of ins.views) {
    if (ins.scenario && v.horizon === ins.scenario.horizon) continue;
    for (const [lv, slot] of [
      [v.stop, 'stop'],
      [v.target, 'target1'],
    ] as const) {
      if (lv === null) continue;
      const price = Number(lv.price);
      if (Number.isFinite(price)) raw.push({ price, label: `${horizonWord(v.horizon).text} ${slot === 'stop' ? '손절' : '목표'}`, tone: SLOT_TONE[slot] });
    }
  }
  const seen = new Set<number>();
  const levels = raw.filter((l) => (seen.has(l.price) ? false : (seen.add(l.price), true)));
  const all = [...closes, ...levels.map((l) => l.price)];
  if (all.length === 0) return { width, height, closes: '', now: null, plan: null, lines: [], lineEnd: width - labelWidth };
  const top = 12;
  const bottom = height - 12;
  let hi = Math.max(...all);
  let lo = Math.min(...all);
  if (hi === lo) {
    hi += 1;
    lo -= 1;
  }
  const pad = (hi - lo) * 0.06;
  hi += pad;
  lo -= pad;
  const y = (p: number) => top + ((hi - p) / (hi - lo)) * (bottom - top);
  const left = 8;
  const lineEnd = width - labelWidth;
  const span = (lineEnd - left) * 0.55;
  const step = closes.length > 1 ? span / (closes.length - 1) : 0;
  const pts = closes.map((c, i) => `${(left + i * step).toFixed(1)},${y(c).toFixed(1)}`).join(' ');
  const nowX = left + (closes.length > 1 ? span : 0);
  const now = closes.length ? { x: nowX, y: y(closes[closes.length - 1]) } : null;
  const entry = ins.scenario?.levels.find((l) => l.slot === 'entry');
  const target = ins.scenario?.levels.find((l) => l.slot === 'target1');
  let plan: string | null = null;
  if (now && entry && target) {
    const ex = nowX + (lineEnd - nowX) * 0.4;
    const tx = lineEnd - 8;
    plan = `${now.x.toFixed(1)},${now.y.toFixed(1)} ${ex.toFixed(1)},${y(Number(entry.level.price)).toFixed(1)} ${tx.toFixed(1)},${y(Number(target.level.price)).toFixed(1)}`;
  }
  const lines: PathLine[] = levels
    .map((l) => ({ y: y(l.price), labelY: y(l.price), label: `${l.label} ${priceText(String(l.price))}`, tone: l.tone, price: l.price }))
    .sort((a, b) => a.y - b.y);
  // 이름표가 12px 안으로 붙으면 아래로 민다(선은 제 자리).
  for (let i = 1; i < lines.length; i++) {
    if (lines[i].labelY - lines[i - 1].labelY < 12) lines[i].labelY = lines[i - 1].labelY + 12;
  }
  return { width, height, closes: pts, now, plan, lines, lineEnd };
}
