/**
 * 자동매매 › 후보(DESK-1101 §5-4 · 시안 A + 한 줄 묶음 탭, 정민님 2026-11-01) 화면 말 — 순수 함수. 원천 = `ui.ai_selection.v1` ·
 * `ui.ai_selection_detail.v1`(서버 값 그대로). 묶음 · 순서 · 순위 · 확신 · 문장은 서버가 정하고, 여기서는 묶음 하나를 고르고 쪽을 나누고
 * 글자로 옮길 뿐이다(등급 · 판정 · 문장을 만들지 않는다 — AGENTS §3).
 */
import type { AiCard, AiCounts, AiFact, AiList, AiMeasure, AiRow, AiScenario, AiSelectionData, AiStockGrade } from '../../data/aiSelection';
import { headClause } from '../../blank';
import { kstHm, kstStamp } from '../../format';
import { say, term } from '../../glossary';
import { ledgerCells } from './candidateLedger';
import { decimalText } from './view';

/** 목록 탭(L-1 · L-5, 정민님 2026-11-03) — 후보(자동매매 대상 중 진입가 1.5 ATR 안) · 워치리스트(자동매매 대상). 행의 목록은 서버가 정한다(`list`). */
export type ListTab = 'CAND' | 'WATCH';

/** 두 탭 — 후보 · 워치리스트(옛 최종 후보 · 규칙 진입 · AI 관심 · 제외 · 관찰 탭을 대신함 — AI 판정은 탭이 아니라 열). */
export const LIST_TABS: readonly { id: ListTab; label: string; list: AiList }[] = [
  { id: 'CAND', label: '후보', list: 'CANDIDATE' },
  { id: 'WATCH', label: '워치리스트', list: 'WATCHLIST' },
];

/** 주소 `?g=` → 탭: `cand` · `watch`, 옛 묶음 값(final · rule · reject · observe)은 후보로, 모르는 값은 null. */
export function tabOf(text: string | null | undefined): ListTab | null {
  const g = (text ?? '').toLowerCase();
  if (g === 'watch') return 'WATCH';
  return ['cand', 'final', 'rule', 'reject', 'observe'].includes(g) ? 'CAND' : null;
}

/** 한 쪽의 행 수. */
export const PAGE_SIZE = 20;

/** 탭의 행 수(서버가 센 수 — `counts.lists`). */
export function listCount(counts: Pick<AiCounts, 'lists'>, tab: ListTab): number {
  return tab === 'CAND' ? counts.lists.candidate : counts.lists.watchlist;
}

/** 탭 하나의 행 — 서버 순서 그대로(각 목록 안 AI 최종 → 규칙 진입 → 카드 점수). 목록 밖(`list` null) 행은 어느 탭에도 없다. */
export function rowsOf(rows: readonly AiRow[], tab: ListTab): AiRow[] {
  const want = LIST_TABS.find((t) => t.id === tab)?.list;
  return rows.filter((r) => r.list === want);
}

/** 처음 여는 탭 — 후보가 있으면 후보, 없고 워치리스트가 있으면 워치리스트, 다 비면 후보. */
export function firstList(counts: Pick<AiCounts, 'lists'>): ListTab {
  return counts.lists.candidate === 0 && counts.lists.watchlist > 0 ? 'WATCH' : 'CAND';
}

/** AI 판정 열(L-5) — 서버 `ai_verdict` 를 용어집 말로: 최종(순위) · 관심 · 반려 · 규칙 · 없음, 툴팁 = AI 한 줄 또는 판정이 없는 까닭(서버 말). */
export function verdictCell(row: Pick<AiRow, 'ai_verdict' | 'ai' | 'observe'>): { text: string; tip: string | null; tone: 'final' | 'watch' | 'reject' | 'rule' | 'observe' } {
  const v = row.ai_verdict;
  if (v === null) return { text: '—', tip: '이 답에 AI 판정 칸 없음(옛 서버)', tone: 'observe' };
  const word = say('aiVerdict', v);
  switch (v) {
    case 'FINAL':
      return { text: row.ai && row.ai.rank !== null ? `${word} ${row.ai.rank}위` : word, tip: row.ai?.one_line ?? null, tone: 'final' };
    case 'WATCH':
      return { text: word, tip: row.ai?.one_line ?? null, tone: 'watch' };
    case 'REJECT':
      return { text: word, tip: row.ai?.one_line ?? null, tone: 'reject' };
    case 'RULE':
      return { text: word, tip: row.observe?.text ?? null, tone: 'rule' };
    case 'NONE':
      return { text: word, tip: row.observe?.text ?? null, tone: 'observe' };
  }
}

/** 종목 등급 칸 — 서버 등급 그대로, 등급 없음은 말로, 칸이 비면 —. */
export function stockGradeText(row: Pick<AiRow, 'stock_grade'>): string {
  if (row.stock_grade === null) return '—';
  return row.stock_grade === 'UNGRADED' ? '등급 없음' : row.stock_grade;
}

/** 셋업 등급 칸 — 카드 등급(S~D)과 점수(ppm → 100점), 카드가 없으면 —. */
export function setupGradeText(row: Pick<AiRow, 'card_grade' | 'score_ppm'>): string {
  if (row.card_grade === null) return '—';
  return row.score_ppm === null ? row.card_grade : `${row.card_grade} · ${Math.round(row.score_ppm / 10_000)}`;
}

/**
 * 진입까지(ATR) — 서버 `entry_distance_atr_milli`(현재가 − 진입가, ATR 의 천분의 일)를 옆 %(`distanceText` — 진입가 − 현재가)와 같은 방향으로
 * 적는다: 값이 움직여야 할 쪽(`−0.67 ATR` = 0.67 ATR 내려야 진입가). 없으면 null.
 */
export function atrDistanceText(milli: number | null): string | null {
  if (milli === null) return null;
  const v = -milli / 1000;
  const sign = v > 0 ? '+' : v < 0 ? '−' : '';
  return `${sign}${Math.abs(v).toFixed(2)} ATR`;
}

/** 쪽 하나 — 범위 밖 쪽은 마지막 쪽으로. */
export function pageOf<T>(items: readonly T[], page: number, size = PAGE_SIZE): { items: T[]; page: number; pages: number } {
  const pages = Math.max(1, Math.ceil(items.length / size));
  const at = Math.min(Math.max(0, Math.floor(page)), pages - 1);
  return { items: items.slice(at * size, at * size + size), page: at, pages };
}

/** AI 최종 등급 칸 — 최종 후보는 순위와 함께, 관찰 · 규칙 진입은 서버가 적은 까닭의 머리말(문장 전체는 `tip`). */
export function gradeCell(row: Pick<AiRow, 'ai' | 'observe'> & { rule_entry?: boolean }): { text: string; tip: string | null; tone: 'final' | 'watch' | 'reject' | 'observe' | 'rule' } {
  if (row.ai === null) {
    const why = headClause(row.observe?.text ?? null);
    return { text: why.head || '관찰', tip: why.tip, tone: row.rule_entry ? 'rule' : 'observe' };
  }
  const word = say('aiGrade', row.ai.grade);
  const tone = row.ai.grade === 'FINAL' ? 'final' : row.ai.grade === 'WATCH' ? 'watch' : 'reject';
  return { text: row.ai.grade === 'FINAL' && row.ai.rank !== null ? `${word} ${row.ai.rank}` : word, tip: null, tone };
}

/** 확신 한 마디 — 판정이 없으면 null. */
export function confidenceText(row: AiRow): string | null {
  return row.ai ? say('aiConfidence', row.ai.confidence) : null;
}

/** 서버 10진 가격 → 화면 글자(천 단위 쉼표), 없으면 null. */
export function priceText(value: string | null): string | null {
  return value === null ? null : decimalText(value);
}

export { distanceText } from './candidateLedger';

/** 상태 칸 — 장부의 단계(서버 `stage`, 세 화면 같은 말), 툴팁 = 기다리는 조건(서버 말)과 러너 관문 미리보기. */
export function stateCell(row: AiRow): { text: string; hot: boolean; tip: string | null } {
  const c = ledgerCells(row);
  const gate = row.gate ? `러너 관문 미리보기 — ${gateWords(row.gate)}` : null;
  return { text: c.stage, hot: c.hot, tip: [row.wait.text, gate].filter(Boolean).join(' · ') || null };
}

/** 이름 칸 — 이름, 없으면 기호(사유는 툴팁). */
export function nameOf(row: AiRow): string {
  return row.name ?? row.symbol ?? row.instrument_id;
}

/** 셋업 이름 — 데스크 용어집(다른 화면과 같은 이름), 용어집에 없으면 서버 이름. 셋업 카드가 없는 행(러너 후보뿐)은 —. */
export function setupText(row: { setup: string | null; setup_name: string | null }): string {
  if (row.setup === null) return row.setup_name ?? '—';
  const t = term('playbook', row.setup);
  return t?.known ? t.text : (row.setup_name ?? row.setup);
}

/** 실행 한 줄 — 언제 분석했는지(KST), 도는 중 · 없음. */
export function runText(d: AiSelectionData, nowMs: number): string {
  const at = (iso: string | null) => (iso ? kstHm(iso, nowMs) : '—');
  if (d.run === null && d.running !== null) return `AI 분석 중 · ${at(d.running.started_at)} 시작`;
  if (d.run === null && d.stalled !== null) return `AI 분석 멈춤 · ${at(d.stalled.started_at)} 시작, 끝 기록 없음`;
  if (d.run === null) return '아직 AI 분석 없음';
  const parts = [`AI 분석 ${at(d.run.finished_at ?? d.run.started_at)}`];
  if (d.status === 'PARTIAL') parts.push(`일부 검수 못 함${d.run.missing ? ` ${d.run.missing}` : ''}`);
  if (d.running !== null) parts.push('다시 분석 중');
  else if (d.stalled !== null) parts.push(`${at(d.stalled.started_at)} 다시 분석이 끝 기록 없이 멈춤`);
  return parts.join(' · ');
}

/** 맨 위 한 줄(L-5) — "후보 N · 워치리스트 M · AI 분석 HH:MM · 시장 판독 요지". 판독이 없으면 그 칸은 비운다. */
export function topLine(d: AiSelectionData, nowMs: number): { candidates: number; watchlist: number; run: string; regime: string | null; read: string | null } {
  const mr = d.market_read;
  return {
    candidates: d.counts.lists.candidate,
    watchlist: d.counts.lists.watchlist,
    run: runText(d, nowMs),
    regime: mr?.regime ? say('aiRegime', mr.regime) : null,
    read: mr?.summary[0]?.text ?? null,
  };
}

/** 근거 한 줄의 이름 — 종목 이야기 항목은 용어집 이름, 그 밖은 서버 이름. */
export function factLabel(f: AiFact): string {
  return f.item ? say('storyItem', f.item, f.label) : f.label;
}

/** 근거 한 줄의 값 — 코드가 값인 사실은 용어집 말로, 시각은 KST 로. */
export function factValue(f: AiFact, nowMs: number): string {
  const c = f.code;
  if (c === null) return f.value;
  switch (c.kind) {
    case 'SETUP':
      return c.code ? setupText({ setup: c.code, setup_name: f.value }) : f.value;
    case 'STRATEGIES':
      return c.codes.map((s) => say('setupPlaybook', s.split('@')[0], s.split('@')[0])).join(' · ');
    case 'GATE':
      return c.code ? say('gateVerdict', c.code) : f.value;
    case 'REGIME':
      return c.code ? say('aiRegime', c.code) : f.value;
    case 'STATE':
      return c.code ? say('storyState', c.code, f.value) : f.value;
    case 'AT':
      return c.code && !Number.isNaN(Date.parse(c.code)) ? kstStamp(c.code, nowMs) : f.value;
    default:
      return f.value;
  }
}

/** ppm → `86%`(정수). */
export function ppmPct(ppm: number | null): string | null {
  return ppm === null ? null : `${Math.round(ppm / 10_000)}%`;
}

/** 종목 등급의 근거 한 줄 — 점수 · 아는 칸 비율 · 출처(후보 행 · 등급 보완 기록). */
export function stockGradeLine(g: AiStockGrade): string {
  if (g.from === 'NONE') return g.blank_reason ? headClause(g.blank_reason).head : '종목 등급 기록 없음';
  const parts: string[] = [];
  const score = ppmPct(g.score_ppm);
  if (score) parts.push(`점수 ${score}`);
  const cov = ppmPct(g.coverage_ppm);
  if (cov) parts.push(`아는 칸 ${cov}`);
  if (g.from === 'RECORD' && g.record_day) parts.push(`${g.record_day.slice(5).replace('-', '.')} 등급 보완 기록`);
  return parts.join(' · ');
}

/** 셋업 카드의 근거 한 줄 — 점수 · 셋업 점수 P · 종목 이야기 S(비중 w). */
export function cardLine(c: AiCard): string {
  const parts = [`점수 ${ppmPct(c.score_ppm)}`];
  if (c.p_ppm !== null) parts.push(`셋업 ${ppmPct(c.p_ppm)}`);
  if (c.s_ppm !== null) parts.push(`종목 이야기 ${ppmPct(c.s_ppm)}${c.w_ppm !== null ? `(비중 ${ppmPct(c.w_ppm)})` : ''}`);
  return parts.join(' · ');
}

/** 점수 카드 지표의 이름 — 셋업 지표는 서버 이름, 종목 이야기 항목은 용어집. */
export function measureName(m: AiMeasure): string {
  return m.name ?? say('storyItem', m.item);
}

/** 점수 카드 지표 한 줄의 값 — 충족도 · 가중, 읽지 못한 항목은 그렇다고. */
export function measureValue(m: AiMeasure): string {
  const w = ppmPct(m.weight_ppm);
  if (!m.known || m.f_ppm === null) return `읽지 못함${w ? ` · 가중 ${w}` : ''}`;
  return `충족 ${ppmPct(m.f_ppm)}${w ? ` · 가중 ${w}` : ''}`;
}

/** 일정 위험 한 줄의 머리 — 종류 · D-n. */
export function eventHead(kind: string, days: number | null): string {
  return `${say('aiEventKind', kind)}${days !== null ? ` · D-${days}` : ''}`;
}

/** 시나리오 사다리 한 줄 — 이름 · 가격(AI 가 옮긴 칸은 옮긴 값과 지금 값) · 색 뜻. */
export interface LadderRow {
  key: string;
  label: string;
  price: string;
  /** AI 가 옮긴 칸의 지금 시나리오 값(검사가 통과하지 못했으면 적용되지 않는다 — `AiScenario.valid`). */
  was: string | null;
  tone: 'tp' | 'now' | 'e' | 'leg' | 'x' | 'sl';
}

/**
 * 가격 축 하나에 목표 · 현재가 · 진입 · 분할 · 무효 · 손절(시안 A 시나리오) — 위에서 아래로 가격 높은 순. AI 가 옮긴 칸(서버
 * `changed`)은 배치가 검사한 뒤 값(`after`)과 지금 값(`was`), 나머지는 지금 시나리오 값. 분할 다리는 AI 가 고치지 않는다.
 */
export function ladderRows(s: AiScenario, current: string | null): LadderRow[] {
  const b = s.before;
  const a = s.after;
  const moved = (key: string) => a !== null && s.changed.includes(key);
  const rows: LadderRow[] = [];
  const one = (key: 'entry' | 'invalidation' | 'stop', label: string, tone: LadderRow['tone']) => {
    const now = b[key];
    const next = moved(key) && a ? a[key] : null;
    const price = next ?? now;
    if (price !== null) rows.push({ key, label, price: decimalText(price), was: next !== null && now !== null && next !== now ? decimalText(now) : null, tone });
  };
  const targets = moved('targets') && a ? a.targets : b.targets;
  targets.forEach((t, i) =>
    rows.push({ key: `tp${i}`, label: targets.length > 1 ? `목표 ${i + 1}` : '목표', price: decimalText(t), was: moved('targets') && i === 0 && b.targets[0] && b.targets[0] !== t ? decimalText(b.targets[0]) : null, tone: 'tp' }),
  );
  if (current !== null) rows.push({ key: 'now', label: '현재가', price: decimalText(current), was: null, tone: 'now' });
  one('entry', '진입', 'e');
  b.ladder.forEach((leg, i) => rows.push({ key: `leg${i}`, label: `분할 ${i + 1}`, price: decimalText(leg), was: null, tone: 'leg' }));
  one('invalidation', '무효', 'x');
  one('stop', '손절', 'sl');
  const num = (r: LadderRow) => Number(r.price.replace(/,/g, ''));
  return rows.sort((x, y) => num(y) - num(x));
}

/** 러너가 진입하는 시나리오 한 줄 — "진입 · 손절(−x.x%) · 무효"(+ 목표가 있으면 손익비). 값 · 손절폭 · 손익비 모두 서버 값(표기만). */
export function tradedLine(s: AiScenario): { text: string; tip: string | null } | null {
  const b = s.before;
  const parts: string[] = [];
  if (b.entry !== null) parts.push(`진입 ${decimalText(b.entry)}`);
  if (b.stop !== null) parts.push(`손절 ${decimalText(b.stop)}${b.risk_pct !== null ? `(${b.risk_pct > 0 ? '−' : b.risk_pct < 0 ? '+' : ''}${Math.abs(b.risk_pct).toFixed(1)}%)` : ''}`);
  if (b.invalidation !== null) parts.push(`무효 ${decimalText(b.invalidation)}`);
  if (b.rr1 !== null) parts.push(`손익비 1 : ${b.rr1.toFixed(2)}`);
  if (!parts.length) return null;
  const tip = [b.risk_pct === null ? b.risk_pct_blank_reason : '손절폭 = (진입 − 손절) ÷ 진입', b.rr1 === null ? b.rr1_blank_reason : null].filter(Boolean).join(' · ');
  return { text: parts.join(' · '), tip: tip || null };
}

/** 조정 뒤 수치의 검사 값 한 줄 — 손절폭 · 첫 목표 손익비 · 무효선 여유(서버가 잰 값, 표기만). */
export function checkLine(s: AiScenario): string | null {
  const parts: string[] = [];
  if (s.risk_pct !== null) parts.push(`손절폭 ${s.risk_pct.toFixed(2)}%`);
  if (s.rr1 !== null) parts.push(`손익비 1 : ${s.rr1.toFixed(2)}`);
  if (s.x_room_atr !== null) parts.push(`무효선 여유 ${s.x_room_atr.toFixed(2)} ATR`);
  return parts.length ? parts.join(' · ') : null;
}

/**
 * 러너 관문 미리보기 한 줄 — 판정(통과 · 막힘 · 미리보기 안 됨)과 막은 자리 · 사유 · 조건(`GATE_4;CAPITAL_DENY;GATE_AI_NOT_FINAL` 꼴 —
 * 게이트 번호 · 미진입 사유 · 조건 코드, 말은 사유 레지스트리 · 용어집).
 */
export function gateWords(gate: { verdict: string; codes: string | null } | null): string | null {
  if (gate === null) return null;
  const parts = [say('gateVerdict', gate.verdict)];
  if (gate.verdict === 'REFUSED' && gate.codes) {
    for (const code of gate.codes.split(';').map((c) => c.trim()).filter(Boolean)) {
      if (code === 'REFUSED' || code === 'PASS') continue;
      const n = /^GATE_(\w+)$/.exec(code);
      if (n && !n[1].includes('_')) parts.push(say('gateNumber', n[1], `게이트 ${n[1]}`));
      else if (term('noTrade', code)?.known) parts.push(headClause(say('noTrade', code)).head);
      else parts.push(headClause(say('gateCondition', code)).head);
    }
  }
  return parts.join(' · ');
}
