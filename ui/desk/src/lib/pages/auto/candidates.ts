/**
 * 자동매매 › 후보(DESK-1101 §5-4 · 시안 A + 한 줄 묶음 탭, 정민님 2026-11-01) 화면 말 — 순수 함수. 원천 = `ui.ai_selection.v1` ·
 * `ui.ai_selection_detail.v1`(서버 값 그대로). 묶음 · 순서 · 순위 · 확신 · 문장은 서버가 정하고, 여기서는 묶음 하나를 고르고 쪽을 나누고
 * 글자로 옮길 뿐이다(등급 · 판정 · 문장을 만들지 않는다 — AGENTS §3).
 */
import type { AiCard, AiCounts, AiFact, AiGroup, AiMeasure, AiRow, AiScenario, AiSelectionData, AiStockGrade } from '../../data/aiSelection';
import { headClause } from '../../blank';
import { kstHm, kstStamp } from '../../format';
import { say, term } from '../../glossary';
import { ledgerCells } from './candidateLedger';
import { decimalText } from './view';

/**
 * 묶음 탭 하나 — 서버 묶음(`AiGroup`), 그리고 관찰 묶음 중 러너가 규칙대로 진입하는 행(`RULE` — 서버 `rule_entry`: AI 검수 대상인데
 * 실패 · 한도 · 시간 초과로 판정이 없어 규칙 진입, 11-02 화면 검수 P1 #2). 관찰 탭은 그 밖의 관찰 행.
 */
export type GroupTab = AiGroup | 'RULE';

/** 한 줄 묶음 탭 — 최종 후보 · 규칙 진입 · AI 관심 · 제외 · 관찰(정민님 "최종후보/관찰/제외 이렇게 한 행에서 선택"). 진입하는 두 묶음(최종 후보 · 규칙 진입)이 앞. AI 관심 = AI 최종 등급 WATCH — 내 관심종목(종목 › 관심종목) · 러너 워치와 다른 말이라 "AI" 를 붙인다(11-01 화면 검수). */
export const GROUP_TABS: readonly { id: GroupTab; label: string }[] = [
  { id: 'FINAL', label: '최종 후보' },
  { id: 'RULE', label: '규칙 진입' },
  { id: 'WATCH', label: 'AI 관심' },
  { id: 'REJECT', label: '제외' },
  { id: 'OBSERVE', label: '관찰' },
];

/** 주소 `?g=` 의 탭 id(소문자) → 탭, 모르는 값은 null. */
export function tabOf(text: string | null | undefined): GroupTab | null {
  const g = (text ?? '').toUpperCase();
  return GROUP_TABS.find((t) => t.id === g)?.id ?? null;
}

/** 한 쪽의 행 수. */
export const PAGE_SIZE = 20;

/** 묶음 수가 읽는 칸 — 서버 `counts` 의 행 · 묶음별 수(단계 · 출처별 수는 읽지 않는다). */
type GroupCounts = Pick<AiCounts, 'all' | 'sa' | 'final' | 'watch' | 'reject' | 'observe' | 'rule_entry'>;

/** 탭의 행 수(서버가 센 수) — 관찰 탭 = 관찰 묶음에서 규칙 진입을 뺀 수(서버의 두 수). */
export function groupCount(counts: GroupCounts, group: GroupTab): number {
  switch (group) {
    case 'FINAL':
      return counts.final;
    case 'RULE':
      return counts.rule_entry;
    case 'WATCH':
      return counts.watch;
    case 'REJECT':
      return counts.reject;
    case 'OBSERVE':
      return Math.max(0, counts.observe - counts.rule_entry);
  }
}

/** 탭 하나의 행 — 서버 순서 그대로. 규칙 진입 · 관찰 = 관찰 묶음을 서버 `rule_entry` 로 가른 것. */
export function rowsOf(rows: readonly AiRow[], group: GroupTab): AiRow[] {
  if (group === 'RULE') return rows.filter((r) => r.group === 'OBSERVE' && r.rule_entry);
  if (group === 'OBSERVE') return rows.filter((r) => r.group === 'OBSERVE' && !r.rule_entry);
  return rows.filter((r) => r.group === group);
}

/** 처음 여는 묶음 — 행이 있는 첫 묶음(탭 순서), 다 비었으면 최종 후보. */
export function firstGroup(counts: GroupCounts): GroupTab {
  return GROUP_TABS.find((t) => groupCount(counts, t.id) > 0)?.id ?? 'FINAL';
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

/** 맨 위 한 줄(§5-4 💡) — "오늘 최종 후보 N · 규칙 진입 M · AI 분석 HH:MM · 시장 판독 요지". 판독이 없으면 그 칸은 비운다. */
export function topLine(d: AiSelectionData, nowMs: number): { finals: number; rule: number; run: string; regime: string | null; read: string | null } {
  const mr = d.market_read;
  return {
    finals: d.counts.final,
    rule: d.counts.rule_entry,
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
