/**
 * 자동매매 › 수익(시안 B 매매 일지형, DESK-1101 §5-6) 화면 글자 — 값은 서버 `ui.runtime_pnl.v1` 그대로(`trade_stats` · `days` ·
 * `realized.sales_days`). 여기서는 단위 · 부호 · 이름표 · 달력 칸 배치만 만든다(더하거나 나누지 않는다 — 달력 칸 색의 진하기만 그달
 * 가장 큰 실현 대비로 정한다, 그리기용 · 곡선을 짚을 때 시작 대비 변동만 두 서버 값의 정확한 10진 뺄셈 — `curvePick`).
 */
import { say } from '../../glossary';
import type { CurvePoint, PnlData, PnlDay, PnlGroup, PnlPeriodId, PnlSaleDay, PnlStatsPeriod } from '../../data/runtimePnl';
import { subDecimal } from './stopLadder';
import { decimalDirection, decimalText } from './view';

export const PERIOD_OPTIONS: readonly { id: PnlPeriodId; label: string }[] = [
  { id: 'today', label: '오늘' },
  { id: 'week', label: '이번 주' },
  { id: 'month', label: '이번 달' },
  { id: 'year', label: '올해' },
  { id: 'since_opening', label: '개설 이후' },
];

export type Tone = 'up' | 'down' | null;

/** 부호 방향 → 의미 색(상승 빨강 · 하락 파랑), 0 · 없음은 색 없음. */
export function toneOf(v: string | null): Tone {
  const d = decimalDirection(v);
  return d === 'up' || d === 'down' ? d : null;
}

/** 금액 글자(통화는 응답의 값 — 원 / USD). `signed` = 양수에 + . */
export function moneyOf(currency: string | null): (v: string | null, signed?: boolean) => string {
  return (v, signed = false) => {
    if (v === null) return '—';
    const t = decimalText(v);
    const s = signed && !t.startsWith('−') && /[1-9]/.test(v) ? `+${t}` : t;
    return currency === 'KRW' ? `${s}원` : `${s}${currency ? ` ${currency}` : ''}`;
  };
}

/** 비율 글자(서버 소수 둘째 자리 문자열) + % — 부호는 서버 값 그대로(− 기호로). */
export function pctOf(v: string | null, signed = false): string | null {
  if (v === null) return null;
  const t = decimalText(v);
  return `${signed && !t.startsWith('−') && /[1-9]/.test(v) ? '+' : ''}${t}%`;
}

/** 사유 문장의 첫 마디(— 앞) — 칸에 짧게, 전문은 툴팁. */
export function headOf(why: string | null | undefined): string | null {
  return why ? why.split(' — ')[0] : null;
}

/** 숫자 여섯 칸 하나. 값이 없으면 `value` = null 이고 `why` 가 그 사유. */
export interface KpiCell {
  key: 'win_rate' | 'payoff' | 'avg_win' | 'avg_loss' | 'drawdown' | 'realized';
  label: string;
  value: string | null;
  tone: Tone;
  /** 값 아래 작은 한 줄(표본 수 · 비용 기준 · 낙폭 금액). */
  sub: string | null;
  why: string | null;
  /** 값의 근거(툴팁) — 계산 정의 · 최고점 → 최저점. */
  tip: string | null;
}

/** 승(익절) · 패(손절) · 본절 수 한 줄 — `3승 2패 1본절 · 6건`(서버 매도 결과와 같은 말, 11-03). */
function countsLine(p: PnlStatsPeriod): string | null {
  if (p.sales === null) return null;
  const parts = [`${p.wins ?? 0}승`, `${p.losses ?? 0}패`, p.even ? `${p.even}본절` : null].filter(Boolean).join(' ');
  return `${parts} · ${p.sales}건`;
}

/**
 * 숫자 여섯 = 승률 · 손익비 · 평균 이익 · 평균 손실 · 최대 낙폭 · 실현 합계. 표본 수를 함께 싣는다(값은 적은 표본이어도 서버가 낸 그대로).
 * `rules` = 서버 `rules`(정의 문장 — 칸의 툴팁), `whyAll` = 통계 묶음 자체가 없을 때의 사유.
 */
export function kpiCells(p: PnlStatsPeriod | null, whyAll: string | null, currency: string | null, rules: Readonly<Record<string, string>>): KpiCell[] {
  const money = moneyOf(currency);
  const blank = (key: KpiCell['key'], label: string): KpiCell => ({ key, label, value: null, tone: null, sub: null, why: whyAll, tip: null });
  if (p === null) {
    return [blank('win_rate', '승률'), blank('payoff', '손익비'), blank('avg_win', '평균 이익'), blank('avg_loss', '평균 손실'), blank('drawdown', '최대 낙폭'), blank('realized', '실현 합계')];
  }
  const dd = p.drawdown;
  const ddWhy = dd === null ? p.drawdown_blank_reason : (dd.why.amount ?? null);
  const ddTip =
    dd === null || dd.amount === null
      ? null
      : [
          dd.trough !== null && dd.peak !== null
            ? `최고 ${money(dd.peak)}(${dd.peak_is_start ? '기간 시작 값' : (dd.peak_session ?? '')}) → 최저 ${money(dd.trough)}(${dd.trough_session ?? ''})`
            : '최고점 아래로 내려간 마감 없음',
          dd.provisional ? '오늘 잠정 값 포함' : null,
          dd.sessions_unvalued ? `값 없는 ${dd.sessions_unvalued}세션 건너뜀 — ${dd.unvalued_reason ?? ''}` : null,
          rules.trade_drawdown ?? null,
        ]
          .filter(Boolean)
          .join('\n');
  return [
    {
      key: 'win_rate',
      label: '승률',
      value: pctOf(p.win_rate),
      tone: null,
      sub: countsLine(p),
      why: p.why.win_rate ?? null,
      tip: [rules.trade_result, rules.trade_sale].filter(Boolean).join('\n') || null,
    },
    {
      key: 'payoff',
      label: '손익비',
      value: p.payoff === null ? null : decimalText(p.payoff),
      tone: null,
      sub: p.sales === null ? null : `이익 ${p.wins ?? 0}건 · 손실 ${p.losses ?? 0}건`,
      why: p.why.payoff ?? null,
      tip: rules.trade_payoff ?? null,
    },
    { key: 'avg_win', label: '평균 이익', value: p.avg_win === null ? null : money(p.avg_win, true), tone: toneOf(p.avg_win), sub: p.wins === null ? null : `${p.wins}건`, why: p.why.avg_win ?? null, tip: null },
    { key: 'avg_loss', label: '평균 손실', value: p.avg_loss === null ? null : money(p.avg_loss, true), tone: toneOf(p.avg_loss), sub: p.losses === null ? null : `${p.losses}건`, why: p.why.avg_loss ?? null, tip: null },
    {
      key: 'drawdown',
      label: '최대 낙폭',
      value: dd === null ? null : pctOf(dd.pct),
      tone: dd === null ? null : toneOf(dd.pct),
      sub: dd === null || dd.amount === null ? null : [money(dd.amount, true), dd.sessions_unvalued ? `값 없는 ${dd.sessions_unvalued}세션 건너뜀` : '마감 기록 기준'].join(' · '),
      why: ddWhy,
      tip: ddTip,
    },
    {
      key: 'realized',
      label: '실현 합계',
      value: p.realized === null ? null : money(p.realized, true),
      tone: toneOf(p.realized),
      sub: p.realized === null ? null : `수수료 · 세금 뺀 값 · 매도 ${p.sales ?? 0}건`,
      why: p.why.realized ?? null,
      tip: rules.trade_result ?? null,
    },
  ];
}

/** 전략별 · 셋업별 표 한 줄. */
export interface GroupLine {
  key: string;
  name: string;
  /** 이름 아래 작은 글(판본 · 사유 전문은 툴팁). */
  sub: string | null;
  tip: string | null;
  sales: string;
  winRate: string;
  realized: string;
  realizedTone: Tone;
  avg: string;
  avgTone: Tone;
}

/** 전략(`setupPlaybook` 용어 — 패키지 이름) · 셋업(`playbook`) 이름, 셋업을 가르지 못한 줄은 사유 문장의 첫 마디. */
export function groupLines(rows: readonly PnlGroup[], by: 'strategy' | 'setup', currency: string | null): GroupLine[] {
  const money = moneyOf(currency);
  return rows.map((r, i) => {
    const unattributed = by === 'setup' && r.setup === null;
    const name = by === 'strategy' ? say('setupPlaybook', r.strategy) : unattributed ? (headOf(r.setup_blank_reason) ?? '셋업 없음') : say('playbook', r.setup);
    const sub = by === 'strategy' ? (r.versions.length ? `판본 ${r.versions.join(' · ')}` : null) : unattributed ? '셋업을 가르지 못함' : null;
    return {
      key: `${by}:${r.strategy ?? r.setup ?? r.reason_code ?? i}`,
      name,
      sub,
      tip: unattributed ? r.setup_blank_reason : null,
      sales: r.sales === null ? '—' : `${r.sales}건`,
      winRate: pctOf(r.win_rate) ?? '—',
      realized: money(r.realized, true),
      realizedTone: toneOf(r.realized),
      avg: money(r.avg, true),
      avgTone: toneOf(r.avg),
    };
  });
}

/** 달력 칸 하나 — 거래 세션(실현 · 매도 수 · 이름 둘), 휴장(평일인데 거래소가 열지 않은 날), 바깥(기록 범위 밖). */
export interface CalendarCell {
  date: string;
  day: number;
  kind: 'session' | 'closed' | 'outside';
  realized: string | null;
  tone: Tone;
  /** 그달 가장 큰 실현 대비 0..1(칸 색 진하기 — 그리기용). */
  weight: number;
  sells: number | null;
  /** 그날 판 종목 이름(실현 큰 순, 서버 `sales_days` 순서) 둘. */
  names: string[];
  provisional: boolean;
  why: string | null;
}

const ymd = (y: number, m: number, d: number) => `${y}-${String(m).padStart(2, '0')}-${String(d).padStart(2, '0')}`;

/** 응답의 세션이 있는 달(`YYYY-MM`), 최근 달 먼저. */
export function calendarMonths(days: readonly PnlDay[]): string[] {
  return [...new Set(days.map((x) => x.session.slice(0, 7)))].sort().reverse();
}

/**
 * `month`(YYYY-MM) 의 평일 달력 — 주마다 월–금 다섯 칸. 세션은 응답의 `days`(거래소 달력이 연 날만 온다), 응답 범위(첫 세션 ~ 마지막
 * 세션) 안의 평일인데 세션이 아니면 휴장, 범위 밖은 바깥 칸.
 */
export function calendarWeeks(d: Pick<PnlData, 'days' | 'sales'>, month: string): CalendarCell[][] {
  const [y, m] = month.split('-').map(Number);
  const byDate = new Map(d.days.map((x) => [x.session, x]));
  const sales = new Map<string, PnlSaleDay>((d.sales?.days ?? []).map((x) => [x.session, x]));
  const sessions = d.days.map((x) => x.session).sort();
  const first = sessions[0] ?? '';
  const last = sessions.at(-1) ?? '';
  const inMonth = d.days.filter((x) => x.session.startsWith(month));
  const peak = Math.max(0, ...inMonth.map((x) => Math.abs(Number(x.realized ?? 0)) || 0));
  const weeks: CalendarCell[][] = [];
  let week: CalendarCell[] = [];
  const lastDay = new Date(Date.UTC(y, m, 0)).getUTCDate();
  for (let day = 1; day <= lastDay; day++) {
    const wd = new Date(Date.UTC(y, m - 1, day)).getUTCDay();
    if (wd === 0 || wd === 6) continue;
    if (wd === 1 && week.length) {
      weeks.push(week);
      week = [];
    }
    if (week.length === 0 && wd > 1) {
      // 달 첫 주의 앞 평일 자리(그 전 달) — 빈 칸으로 맞춘다.
      for (let pad = 1; pad < wd; pad++) week.push({ date: '', day: 0, kind: 'outside', realized: null, tone: null, weight: 0, sells: null, names: [], provisional: false, why: null });
    }
    const date = ymd(y, m, day);
    const row = byDate.get(date);
    const sale = sales.get(date);
    if (row) {
      const v = row.realized;
      week.push({
        date,
        day,
        kind: 'session',
        realized: v,
        tone: toneOf(v),
        weight: v === null || peak === 0 ? 0 : Math.min(1, Math.abs(Number(v)) / peak),
        sells: row.realized_sells,
        names: (sale?.instruments ?? []).slice(0, 2).map((r) => r.name ?? r.symbol ?? r.instrument_id),
        provisional: row.provisional,
        why: v === null ? row.realized_blank_reason : null,
      });
    } else {
      const inside = first !== '' && date > first && date < last;
      week.push({ date, day, kind: inside ? 'closed' : 'outside', realized: null, tone: null, weight: 0, sells: null, names: [], provisional: false, why: null });
    }
  }
  if (week.length) weeks.push(week);
  return weeks;
}

// ───────────── 계좌 곡선 짚기(정민님 11-03 — 손으로 누르면 과거 기록 · 머리에 그날 날짜) ─────────────

/**
 * 곡선에서 짚은 한 점 — 머리 줄(폰 큰 숫자 · PC 곡선 머리)이 기간 요약 대신 이 점을 말한다. 값은 서버 점 글자 그대로, 변동은 곡선 시작
 * (점선 가로줄 — 개설 금액, 없으면 첫 기록 점) 대비 두 서버 값의 정확한 10진 뺄셈(비율은 소수 둘째 자리). 기록 없는 점은 값 · 변동 없이
 * 서버 사유.
 */
export interface CurvePick {
  index: number;
  /** 점 이름표(세션 `YYYY-MM-DD`, 주 · 월 = 그 묶음의 마지막 마감). */
  label: string;
  total: string | null;
  /** 기록 없는 점의 서버 사유. */
  why: string | null;
  provisional: boolean;
  restored: boolean;
  /** 시작점 자신(개설 금액). */
  start: boolean;
  /** 견주는 시작 이름(`개설` · 첫 기록 점의 날짜). */
  base: string | null;
  change: string | null;
  pct: string | null;
}

/** 곡선 안 가로 자리(viewBox 좌표) → 가장 가까운 점 번호(양 끝으로 붙임) — 모든 점이 닿는다. 점이 없으면 null. */
export function pickIndex(x: number, width: number, padL: number, padR: number, n: number): number | null {
  if (n <= 0 || !Number.isFinite(x)) return null;
  if (n === 1) return 0;
  const span = width - padL - padR;
  if (span <= 0) return 0;
  const i = Math.round(((x - padL) / span) * (n - 1));
  return Math.min(n - 1, Math.max(0, i));
}

/** 짚은 점 `i` 의 머리 줄 사실(곡선 점 목록 `pts` — `curvePoints`). 범위 밖이면 null. */
export function curvePick(pts: readonly CurvePoint[], i: number): CurvePick | null {
  const p = pts[i];
  if (!p) return null;
  const first = pts.find((q) => q.text !== null) ?? null;
  const base = first ? (first.start ? '개설' : first.label) : null;
  let change: string | null = null;
  let pct: string | null = null;
  if (p.text !== null && first && first.text !== null && first !== p) {
    change = subDecimal(p.text, first.text);
    const b = Number(first.text);
    const c = change === null ? NaN : Number(change);
    pct = Number.isFinite(c) && Number.isFinite(b) && b !== 0 ? ((c / b) * 100).toFixed(2) : null;
  }
  return {
    index: i,
    label: p.label,
    total: p.text,
    why: p.text === null ? p.reason : null,
    provisional: p.provisional,
    restored: p.restored,
    start: p.start,
    base: first === p ? null : base,
    change,
    pct,
  };
}

/**
 * 짚은 점의 머리 줄 세 칸 — 이름(날짜 · 진행 중 · 개설) · 큰 숫자(그 점 총평가) · 아래 한 줄(시작 대비 변동 · 비율 · 복원한 마감,
 * 기록 없는 점은 서버 사유 첫 마디). 금액 글자는 `money`(응답 통화).
 */
export function pickHead(
  pick: CurvePick,
  money: (v: string | null, signed?: boolean) => string,
): { label: string; value: string; tone: Tone; sub: string | null } {
  const label = `${pick.label}${pick.start ? ' 개설' : pick.provisional ? ' 진행 중' : ''} 총평가`;
  if (pick.total === null) return { label, value: '—', tone: null, sub: headOf(pick.why) ?? '그날 마감 기록 없음' };
  const diff = pick.base && pick.change !== null ? `${pick.base} 대비 ${money(pick.change, true)}${pick.pct !== null ? ` · ${pctOf(pick.pct, true)}` : ''}` : null;
  const sub = [diff, pick.restored ? '복원한 마감' : null].filter((x): x is string => x !== null).join(' · ') || null;
  return { label, value: money(pick.total), tone: toneOf(pick.change), sub };
}
