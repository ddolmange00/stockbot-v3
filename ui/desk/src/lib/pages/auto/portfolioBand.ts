/**
 * 자동매매 › 포트폴리오 맨 위 띠(DESK-1101 §5-5 시안 B) — 같은 답 `ui.runtime_portfolio.v1` 을 한 번 읽은 값만 글자로 바꾼다:
 * 총평가(`pnl.total_eval` — 증권사 총평가금액) · 현금(같은 증권사 응답의 주문가능현금 `capital.check.orderable_cash` 하나 — 예수금 · 신규 진입 가능은
 * 계좌 상세에) · 평가손익(`pnl.unrealized`) · 오늘 실현(`pnl.realized_today` — 수익 화면 머리 · 체결 합계와 같은 서버 계산 `account_pnl::block`) ·
 * 손절 시 위험(`risk_budget` 지금 손절선 기준 위험, 경고선은 서버가 표시용으로 준 눈금) · 배분(`allocation` 원가 share_bp).
 * 더하거나 나누지 않는다 — 막대 · 도넛의 비율은 서버 bp 를 % 로 옮길 뿐, 빈 값은 0 이 아니라 서버 사유의 머리말.
 */
import { headClause, NO_REASON } from '../../blank';
import type { Allocation, RiskBudget, RuntimePortfolioData } from '../../data/runtime';
import { kstHm } from '../../format';
import { say } from '../../glossary';
import { capNum, capUnit } from './capital';
import { decimalDirection } from './view';

export interface BandCell {
  key: 'total' | 'cash' | 'unrealized' | 'realized' | 'risk';
  label: string;
  /** 단위 없는 금액 · % 글자 — 없으면 null(그 칸은 `why`). */
  value: string | null;
  unit: string;
  tone: 'up' | 'down' | null;
  /** 값 아래 작은 줄. */
  sub: string | null;
  /** 값이 없는 까닭의 머리말. */
  why: string | null;
  /** 툴팁 — 값의 정의 · 출처 · 사유 전문. */
  tip: string | null;
}

const toneOf = (v: string | null): 'up' | 'down' | null => {
  const d = decimalDirection(v);
  return d === 'up' || d === 'down' ? d : null;
};
const plus = (v: string, currency: string) => `${Number(v) > 0 ? '+' : ''}${capNum(v, currency)}`;
const bpPct = (bp: number) => `${(bp / 100).toFixed(2)}`;
const head = (why: string | null | undefined) => headClause(why ?? NO_REASON).head;

/** 다섯 칸(배분 도넛은 `allocParts`). */
export function bandCells(d: RuntimePortfolioData, nowMs: number): BandCell[] {
  const p = d.pnl;
  const cap = d.capital;
  const cur = p?.currency ?? cap?.currency ?? d.account?.currency ?? (d.market === 'KR' ? 'KRW' : 'USD');
  const unit = capUnit(cur);
  const pnlWhy = d.pnl_blank_reason ?? '계좌 손익 묶음 없음';
  const out: BandCell[] = [];

  // 총평가 — 증권사 총평가금액, 아래 = 조회 시각(잠정이면 그 말 — 까닭은 서버 문장: 마감 뒤 정산 전 · 장중 집행기 추정 흐름 포함, O-26).
  const t = p?.total_eval ?? null;
  out.push({
    key: 'total',
    label: t?.label ?? '총평가',
    value: t?.amount != null ? capNum(t.amount, cur) : null,
    unit,
    tone: null,
    sub: t?.amount != null ? [t.as_of ? `증권사 ${kstHm(t.as_of, nowMs)} 조회` : '증권사 총평가금액', t.provisional ? '잠정' : null].filter(Boolean).join(' · ') : null,
    why: t ? (t.amount === null ? head(t.blank_reason) : null) : head(pnlWhy),
    tip: [t?.yardstick, t?.provisional_reason, t?.amount === null ? t.blank_reason : p ? null : pnlWhy].filter(Boolean).join('\n') || null,
  });

  // 현금 — 증권사 주문가능현금 하나. 러너가 판단한 현금과 다르면 · 추매 예약 · 걸린 매수가 있으면 아래 줄에(같은 답의 값).
  if (cap) {
    const sub: string[] = [];
    const gap = cap.plan_cash_vs_orderable;
    if (gap !== null && Number(gap) !== 0) sub.push(`러너 판단 현금과 ${plus(gap, cur)}`);
    if (cap.addbuy_reserved.amount !== null && Number(cap.addbuy_reserved.amount) > 0) sub.push(`추매 예약 ${capNum(cap.addbuy_reserved.amount, cur)}`);
    if ((cap.working_buys.count ?? 0) > 0) sub.push(`걸린 매수 ${cap.working_buys.count}건`);
    out.push({
      key: 'cash',
      label: '현금',
      value: cap.orderable_cash !== null ? capNum(cap.orderable_cash, cur) : null,
      unit,
      tone: null,
      sub: cap.orderable_cash !== null ? (sub.length ? sub.join(' · ') : '주문 가능') : null,
      why: cap.orderable_cash === null ? head(cap.orderable_cash_blank_reason) : null,
      tip: ['증권사 주문가능현금(걸린 매수 주문 금액을 이미 뺀 값)', cap.orderable_cash === null ? cap.orderable_cash_blank_reason : null, cap.basis].filter(Boolean).join('\n'),
    });
  } else {
    out.push({ key: 'cash', label: '현금', value: null, unit, tone: null, sub: null, why: head(d.capital_blank_reason ?? '자금 블록 없음'), tip: d.capital_blank_reason });
  }

  // 평가손익 — 평단 대비(수수료 전), 아래 = 수익률 · 종목 수.
  const u = p?.unrealized ?? null;
  out.push({
    key: 'unrealized',
    label: u?.label ?? '평가손익',
    value: u?.amount != null ? plus(u.amount, cur) : null,
    unit,
    tone: toneOf(u?.amount ?? null),
    sub: u?.amount != null ? [u.pct !== null ? `${Number(u.pct) > 0 ? '+' : Number(u.pct) < 0 ? '−' : ''}${u.pct.replace(/^-/, '')}%` : null, u.rows !== null ? `${u.rows}종목` : null].filter(Boolean).join(' · ') || null : null,
    why: u ? (u.amount === null ? head(u.blank_reason) : null) : head(pnlWhy),
    tip: [u?.yardstick, u?.amount === null ? u.blank_reason : p ? null : pnlWhy].filter(Boolean).join('\n') || null,
  });

  // 오늘 실현 — 수익 화면과 같은 서버 값. 아래 = 세션 · 매도 건수.
  const r = p?.realized_today ?? null;
  out.push({
    key: 'realized',
    label: r?.label ?? '오늘 실현',
    value: r?.amount != null ? plus(r.amount, cur) : null,
    unit,
    tone: toneOf(r?.amount ?? null),
    sub: r?.amount != null ? [r.session ? `${r.session.slice(5).replace('-', '.')} 세션` : null, r.sells !== null ? (r.sells > 0 ? `매도 ${r.sells}건` : '매도 없음') : null].filter(Boolean).join(' · ') || null : null,
    why: r ? (r.amount === null ? head(r.blank_reason) : null) : head(pnlWhy),
    tip: [r?.yardstick, r?.amount === null ? r.blank_reason : p ? null : pnlWhy].filter(Boolean).join('\n') || null,
  });

  // 손절 시 위험 — 지금 손절선에서 다 나가면 잃는 몫(자본 기준 대비 %), 아래 = 그 금액. 이름은 후보 머리의 '위험 예산 사용'(동결 1R 합)과
  // 가른다(같은 이름 다른 값 금지 — DESK-1101 §5-11).
  const rb = d.risk_budget;
  const riskWhy = d.account_blank_reason ?? d.blank_reason ?? '위험 예산 없음';
  out.push({
    key: 'risk',
    label: '손절 시 위험',
    value: rb?.at_stop_risk_bp != null ? bpPct(rb.at_stop_risk_bp) : null,
    unit: '%',
    tone: null,
    sub: rb && rb.at_stop_risk !== null ? `손절 시 −${capNum(rb.at_stop_risk.replace(/^-/, ''), cur)}${unit === '원' ? '원' : ` ${unit}`}` : null,
    why: rb ? (rb.at_stop_risk_bp === null ? head(rb.blank_reason) : null) : head(riskWhy),
    tip: rb ? riskTip(rb) : riskWhy,
  });
  return out;
}

/** 위험 예산 칸 툴팁 — 동결 1R 합 · 걸린 주문 포함 · 종목당 1R · 손절선 없는 로트 · 자본 기준의 서버 사유. */
function riskTip(rb: RiskBudget): string {
  const pct = (bp: number | null) => (bp === null ? '—' : `${bpPct(bp)}%`);
  return [
    `지금 손절선 기준 위험 ${pct(rb.at_stop_risk_bp)} · 걸린 주문 포함 ${pct(rb.committed_risk_bp)} · 진입 위험 합 ${pct(rb.used_bp)}`,
    rb.reference.per_name_1r_bp !== null ? `종목당 한도 ${pct(rb.reference.per_name_1r_bp)}` : null,
    rb.positions_without_1r > 0 ? `손절선 없는 보유 ${rb.positions_without_1r}건 — 합에서 빠짐` : null,
    rb.blank_reason,
  ]
    .filter(Boolean)
    .join('\n');
}

/**
 * 위험 막대 — 채움 = 지금 손절선 기준 위험, 눈금 = 서버가 표시용으로 준 경고선(넘어도 색을 바꾸지 않는다 — 판정 아님). 막대 끝 = 둘 중 큰 값의
 * 1.25 배(배치일 뿐). 값이 없으면 null.
 */
export function riskBar(rb: RiskBudget | null): { fill: number; warn: number | null; warnText: string | null } | null {
  if (!rb || rb.at_stop_risk_bp === null) return null;
  const warn = rb.reference.heat_warning_bp;
  const scale = Math.max(rb.at_stop_risk_bp, warn ?? 0, 1) * 1.25;
  return {
    fill: Math.min(100, (Math.max(0, rb.at_stop_risk_bp) / scale) * 100),
    warn: warn !== null ? (warn / scale) * 100 : null,
    warnText: warn !== null ? `경고선 ${bpPct(warn)}%` : null,
  };
}

/**
 * 배분 도넛의 조각 — 서버 원가 구성(러너 장부의 현금 · 예약 · 투입 원가 · 보유분 수수료)과 그 share_bp. 0 인 조각은 범례에서 뺀다. 장부 현금은
 * 띠의 '현금'(증권사 주문가능현금)과 다른 값이라 이름을 '장부 현금'으로 가른다(같은 이름 다른 값 금지).
 */
export function allocParts(al: Allocation | null): { key: string; label: string; share_bp: number; text: string }[] {
  if (!al) return [];
  return al.components
    .filter((c): c is typeof c & { share_bp: number } => c.share_bp !== null && c.share_bp > 0)
    .map((c) => ({ key: c.key, label: c.key === 'CASH' ? '장부 현금' : say('bookComponent', c.key, c.key), share_bp: c.share_bp, text: `${(c.share_bp / 100).toFixed(1)}%` }));
}
