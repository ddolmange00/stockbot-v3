/**
 * 모의투자 탭의 폰 한 행 · 시트(정민님 10-26 폰 문법 — 한 항목 = 이름 + 회색 한 줄 | 큰 숫자 + 작은 줄, 나머지는 눌러서 시트).
 * 대회 수익률 · 수상 조건 넷 · 확인 필요 주문 · 대사 불일치. 값 · 사유는 서버 그대로 — 고르고 글자로 옮길 뿐(새 판정 없음).
 * 주문 번호 · 의도 id · 증권사 응답 코드 · 계산식 · 원문 JSON 은 툴팁(hint)에만 — 화면 글자로 내지 않는다.
 */
import { headClause } from '../../blank';
import { say } from '../../glossary';
import type { Fact } from '../../widgets/FactList.svelte';
import { shareText } from './ledger';
import { conditionText, signedText, type Condition, type Contest, type DivergenceGroup, type UnknownOrder } from './paper';
import { fact } from './phoneFact';
import { decimalDirection, decimalText, moneyText } from './view';

/** PhoneRow 한 행의 글자(값 없음 = '—'). */
export interface PaperLine {
  title: string;
  aside: string | null;
  line: string;
  value: string;
  tone: 'up' | 'down' | null;
  note: string | null;
}

/** 시각 글자(화면의 `stamp` — 분 단위 KST, 없으면 '시각 없음'). */
export type Stamp = (iso: string | null) => string;

/** 조건 한 줄의 이름 · 단위(`CONDITION_ROWS` 한 칸). */
export interface ConditionRowSpec {
  key: string;
  label: string;
  unit: string;
}

const toneOf = (v: string | null): 'up' | 'down' | null => {
  const d = decimalDirection(v);
  return d === 'up' || d === 'down' ? d : null;
};

/** 'YYYY-MM-DD' → 'MM.DD'(데스크 표기와 같다). */
const md = (day: string) => day.slice(5).replace('-', '.');

/** 대회 수익률 한 행 — 수익률 크게, 총평가와 조회 시각은 작은 줄. 값이 없으면 서버 사유의 머리말. */
export function contestRow(c: Contest, currency: string, stamp: Stamp): PaperLine {
  const r = c.return;
  const when = r.total_eval_input !== null ? `${stamp(r.total_eval_input.at)} 조회` : `예수금 ${stamp(r.deposit.at)} · 보유 평가 ${stamp(r.holdings_value.at)}`;
  if (r.return_pct === null) {
    return { title: '대회 수익률', aside: null, line: headClause(r.blank_reason).head || '수익률 값 없음', value: '—', tone: null, note: null };
  }
  return {
    title: '대회 수익률',
    aside: [r.base_label, r.status !== 'LIVE' ? say('conditionStatus', r.status) : null].filter(Boolean).join(' · ') || null,
    line: r.total_eval !== null ? `총평가 ${moneyText(r.total_eval, currency)}` : when,
    value: `${signedText(r.return_pct)}%`,
    tone: toneOf(r.return_pct),
    note: r.total_eval !== null ? when : null,
  };
}

/** 대회 수익률 시트 — 수익률 · 총평가 · 조회 시각 · 대회 기간 · 체결 · 매수 · 매도 · 대상 종목(데스크 툴팁에 있던 것까지). */
export function contestFacts(c: Contest, currency: string, stamp: Stamp): Fact[] {
  const r = c.return;
  const s = c.symbols;
  return [
    fact('대회 수익률', r.return_pct !== null ? `${signedText(r.return_pct)}%` : null, r.blank_reason, r.formula, toneOf(r.return_pct)),
    fact('총평가', r.total_eval !== null ? moneyText(r.total_eval, currency) : null, '총평가 값 없음', r.total_eval_input?.source_tr ? `증권사 잔고 총평가 · ${r.total_eval_input.source_tr}` : '증권사 잔고 총평가'),
    r.total_eval_input !== null
      ? fact('조회 시각', stamp(r.total_eval_input.at))
      : fact('예수금 · 보유 평가 시각', `${stamp(r.deposit.at)} · ${stamp(r.holdings_value.at)}`),
    ...(r.status !== 'LIVE' ? [fact('상태', say('conditionStatus', r.status))] : []),
    ...(r.definition_uncertain ? [fact('확인 필요', uncertainText(r.definition_uncertain))] : []),
    fact('대회 기간', `${md(c.window.first_day)} ~ ${md(c.window.last_day)}`),
    fact('기간 안 체결', `${c.fills_in_window}건`),
    ...(c.fills_outside_window > 0 ? [fact('기간 밖 체결', `${c.fills_outside_window}건 제외`)] : []),
    ...(c.trade_amount.buy !== null ? [fact('매수', moneyText(c.trade_amount.buy, currency))] : []),
    ...(c.trade_amount.sell !== null ? [fact('매도', moneyText(c.trade_amount.sell, currency))] : []),
    ...(s.list ? [fact('대회 대상 종목', `${s.list.size}개${s.list.base_date ? ` · ${s.list.base_date} 기준` : ''}`)] : []),
    ...(s.outside_list.length ? [fact('대상 밖 종목', `${s.outside_list.length}개`, null, s.outside_list.join(', '))] : []),
    ...(s.unresolved.length ? [fact('종목 확인 못한 체결', `${s.unresolved.length}건`, null, s.unresolved.join(', '))] : []),
  ];
}

/** 수상 조건 한 행 — 지금 값 크게, 목표는 작은 줄, 진행(충족 · %)과 상태는 회색 줄. */
export function conditionRow(row: ConditionRowSpec, cond: Condition, currency: string): PaperLine {
  const t = conditionText(cond, row.unit, currency);
  const state = cond.status !== 'READY' ? say('conditionStatus', cond.status) : null;
  const progress = t.value !== null ? (cond.met ? '충족' : `진행 ${shareText(cond.progress_bp)}`) : null;
  return {
    title: row.label,
    aside: null,
    line: [progress, state].filter(Boolean).join(' · ') || say('conditionStatus', cond.status),
    value: t.value ?? '—',
    tone: null,
    note: `목표 ${t.target}`,
  };
}

/** 수상 조건 시트 — 지금 값 · 목표 · 진행 · 상태 · 기준(데스크 툴팁의 정의 문장) · 확인 필요. */
export function conditionFacts(row: ConditionRowSpec, cond: Condition, currency: string): Fact[] {
  const t = conditionText(cond, row.unit, currency);
  const def = headClause(cond.definition);
  return [
    fact('지금', t.value, cond.blank_reason),
    fact('목표', t.target),
    fact('진행', t.value !== null ? (cond.met ? '충족' : shareText(cond.progress_bp)) : null, cond.blank_reason),
    fact('상태', say('conditionStatus', cond.status)),
    fact('기준', def.head || null, '기준 문장 없음', def.tip),
    ...(cond.definition_uncertain ? [fact('확인 필요', uncertainText(cond.definition_uncertain))] : []),
  ];
}

/** 서버의 '확인 전' 문장 — 앞의 표식 `[U]` 만 뗀다(이름 칸이 '확인 필요'). */
export const uncertainText = (s: string) => s.replace(/^\[U\]\s*/, '');

/** 확인 필요 주문 한 행 — 종목 | 매수/매도 · 수량, 회색 줄 = 무엇(원천) · 시각. */
export function unknownRow(u: UnknownOrder, name: string, stamp: Stamp): PaperLine {
  const qty = u.qty ? `${decimalText(u.qty)}주` : null;
  return {
    title: name,
    aside: null,
    line: `${say('unknownSource', u.source)} · ${stamp(u.at)}`,
    value: [u.side ? say('side', u.side) : null, qty].filter(Boolean).join(' ') || '—',
    tone: null,
    note: null,
  };
}

/** 주문 · 의도 · 증권사 응답 번호(툴팁 전용 — 데스크 줄 툴팁과 같은 글). */
export function unknownIds(u: UnknownOrder): string | null {
  return [u.order_id ? `주문 ${u.order_id}` : u.intent_id ? `의도 ${u.intent_id}` : null, u.msg_cd ? `증권사 응답 ${u.msg_cd}` : null].filter(Boolean).join(' · ') || null;
}

export function unknownFacts(u: UnknownOrder, name: string, stamp: Stamp): Fact[] {
  return [
    fact('무엇', say('unknownSource', u.source), null, unknownIds(u)),
    fact('종목', name),
    fact('구분', u.side ? say('side', u.side) : null, '구분 값 없음'),
    fact('수량', u.qty ? `${decimalText(u.qty)}주` : null, '수량 값 없음'),
    fact('시각', u.at ? stamp(u.at) : null, '시각 없음'),
    ...(u.detail ? [fact('설명', u.detail)] : []),
  ];
}

/** 대조가 기대한 값(서버 원문) — 수량 하나뿐인 객체면 'n주', 그 밖의 객체 · 배열은 null(시트에서 원문은 툴팁), 글 · 숫자는 그대로. */
export function expectedText(raw: string): string | null {
  let v: unknown;
  try {
    v = JSON.parse(raw);
  } catch {
    return raw;
  }
  if (v === null || typeof v !== 'object') return raw;
  if (Array.isArray(v)) return null;
  const q = (v as Record<string, unknown>).qty;
  return Object.keys(v).length === 1 && (typeof q === 'number' || typeof q === 'string') ? `${decimalText(String(q))}주` : null;
}

/** 대사 불일치 한 묶음 한 행 — 상태 | 종목 수, 회색 줄 = 종목 이름(둘까지 + 외 n), 작은 줄 = 최근 시각. */
export function divergenceRow(g: DivergenceGroup, names: string[], stamp: Stamp): PaperLine {
  const shown = names.slice(0, 2).join(' · ');
  return {
    title: say('reconcileState', g.state),
    aside: null,
    line: names.length > 2 ? `${shown} 외 ${names.length - 2}` : shown,
    value: `${g.rows.length}종목`,
    tone: null,
    note: `최근 ${stamp(g.latest)}`,
  };
}

export function divergenceFacts(g: DivergenceGroup, names: string[], stamp: Stamp): Fact[] {
  return [
    fact('상태', say('reconcileState', g.state), null, g.detail || null),
    fact('종목', names.join(' · ') || null, '종목 이름 없음'),
    fact('기대', expectedText(g.expected), '형식 밖 값(원문은 툴팁)', g.expected),
    ...(g.observedQty !== null ? [fact('관측 보유', `${g.observedQty}주`)] : []),
    ...(g.observedOrders !== null ? [fact('관측 주문', `${g.observedOrders}건`)] : []),
    fact('최근', g.latest ? stamp(g.latest) : null, '시각 없음'),
  ];
}
