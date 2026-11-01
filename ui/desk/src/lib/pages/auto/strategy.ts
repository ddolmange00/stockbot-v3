/**
 * 자동매매 › 전략 칸 글자(DESK-1101 §5-7 시안 B) — 값은 `ui.strategies.v1` 서버 값 그대로, 여기서는 글자 모양(부호 · 자릿수 · 낱말)만 고른다.
 * 이름 · 상태 · 진입 방식 · 규칙 문장은 서버 말이고, 평가손익 합도 서버가 더한 값이다(화면은 더하지 않는다).
 */
import { NO_REASON } from '../../blank';
import { say } from '../../glossary';
import type { Strategy, StrategyLot, StrategySetup } from '../../data/strategies';
import { priceText } from '../analysis/view';
import { decimalDirection } from './view';

export type Tone = 'up' | 'down' | null;

export interface Cell {
  text: string;
  tone: Tone;
  tip: string | null;
}

const toneOf = (v: string | null): Tone => {
  const d = decimalDirection(v);
  return d === 'up' || d === 'down' ? d : null;
};

/** 부호 붙은 금액(서버 10진 문자열) — 0 은 부호 없이. */
export function signedText(v: string): string {
  return decimalDirection(v) === 'up' ? `+${priceText(v)}` : priceText(v);
}

/** 전략 이름 — 서버 이름, 없으면 코드(흐림 · 사유 툴팁). */
export function nameOf(s: Strategy): { text: string; known: boolean; tip: string | null } {
  return s.name !== null ? { text: s.name, known: true, tip: null } : { text: s.strategy_id, known: false, tip: s.name_blank_reason ?? NO_REASON };
}

/** 이름 밑 작은 한 줄 — 판 · 상태 · 진입 방식(서버 말). */
export function metaLine(s: Strategy): string {
  return [s.version, s.status_text, s.entry_word].filter(Boolean).join(' · ');
}

/** 로트 칸 — 보유 로트 수(체결 전이 있으면 덧붙임). */
export function lotsText(s: Strategy): string {
  const held = `${s.lots.toLocaleString('ko-KR')}로트`;
  return s.waiting > 0 ? `${held} · 체결 전 ${s.waiting}` : held;
}

/** 전략 평가손익 합(서버 합) — 없으면 빈칸 + 사유. 보유가 없으면 0 이 아니라 '—'. */
export function pnlCell(s: Strategy): Cell {
  if (s.unrealized !== null) return { text: signedText(s.unrealized), tone: toneOf(s.unrealized), tip: null };
  return { text: '—', tone: null, tip: s.unrealized_blank_reason ?? NO_REASON };
}

/** 수익률 화면 글자 — 소수 둘째 자리 고정(+6.00% · −1.33%, 2026-11-02 화면 점검: 줄마다 자릿수가 달라 열이 들쭉날쭉). 값은 서버 그대로. */
function pctText(v: string): string {
  const n = Number(v);
  if (!Number.isFinite(n)) return `${v}%`;
  const body = Math.abs(n).toFixed(2);
  return `${n > 0 ? '+' : n < 0 ? '−' : ''}${body}%`;
}

/** 로트 한 줄의 평가손익 · 수익률 — 체결 전이면 빈칸. */
export function lotPnl(l: StrategyLot): { pnl: Cell; pct: Cell } {
  if (!l.held) return { pnl: { text: '', tone: null, tip: '체결 전 — 보유가 아님' }, pct: { text: '', tone: null, tip: null } };
  const pnl: Cell = l.unrealized !== null ? { text: signedText(l.unrealized), tone: toneOf(l.unrealized), tip: null } : { text: '—', tone: null, tip: l.unrealized_blank_reason ?? NO_REASON };
  const pct: Cell =
    l.unrealized_pct !== null
      ? { text: pctText(l.unrealized_pct), tone: toneOf(l.unrealized_pct), tip: null }
      : { text: '—', tone: null, tip: l.unrealized_pct_blank_reason ?? NO_REASON };
  return { pnl, pct };
}

/** 로트의 수량 · 평단 칸 — 출처가 러너 장부면 툴팁에 적는다(증권사 잔고가 기본). */
export function lotSourceTip(l: StrategyLot): string | null {
  if (!l.held) return '체결 전 — 진입 지정가(평단 아님)';
  return l.source === 'RUNNER' ? '러너 장부 값 — 증권사 잔고 행이 이 로트만의 것이 아님' : null;
}

/** 찾는 자리의 셋업 이름(용어집) — 같은 셋업의 타이밍이 여럿이면 한 번만. */
export function setupNames(setups: readonly StrategySetup[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const s of setups) {
    if (seen.has(s.code)) continue;
    seen.add(s.code);
    out.push(say('setup', s.code, s.code));
  }
  return out;
}

/** 배포 세트 밖 전략의 로트(서버가 행에 접지 않고 따로 보냄) — 있을 때만 한 줄. */
export function outsideText(outside: readonly { strategy_id: string; name: string | null; symbol: string | null }[]): string | null {
  if (outside.length === 0) return null;
  const ids = [...new Set(outside.map((l) => l.strategy_id))].join(' · ');
  return `배포 세트에 지금 판이 없는 전략의 로트 ${outside.length}개 — ${ids}`;
}

/** 목록에서 고른 전략 — 고른 열쇠가 없거나 사라졌으면 첫 전략(PC 는 늘 하나를 보인다). */
export function pickStrategy(all: readonly Strategy[], key: string | null, fallback: boolean): Strategy | null {
  const hit = key ? all.find((s) => s.key === key) : undefined;
  if (hit) return hit;
  return fallback ? (all[0] ?? null) : null;
}
