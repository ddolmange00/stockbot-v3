/**
 * 종목 상세 한 부품(시안 "A+ · 정보 | AI 판단", 정민님 11-03 — 보유 · 후보 · 관심 · 꿀종목 네 자리)의 칸 글자. 값은 서버 것 그대로이고
 * 여기서 하는 일은 줄을 잇고 칸 글자를 고르는 것뿐이다(D-n · 현재가 대비 % 같은 산수는 서버 값끼리). 빈 칸은 서버 사유를 그대로 —
 * 같은 사유가 여러 칸에 되풀이되면 한 줄로 접는다(`foldRepeatedWhy` 와 같은 규칙).
 */
import { headClause } from '../../../blank';
import type { AiRow, AiSelectionData, AiSelectionDetail, AiSetup } from '../../../data/aiSelection';
import type { AlertGroup } from '../../../data/alertFeed';
import type { EventRow } from '../../../data/briefing';
import { disclosureCashText } from '../../../disclosureCash';
import type { Block, EarningsEvents, NewsActivity, NewsBody } from '../../../data/instrument';
import { kstHm, tradeDay } from '../../../format';
import { say } from '../../../glossary';
import { priceText } from '../../analysis/view';
import { setupText } from '../../auto/candidates';

export type Place = 'held' | 'candidate' | 'interest' | 'honey';
export type Tone = 'up' | 'down' | null;

/** 오늘 줄 · 칸 하나 — 글자 · 색 뜻(등락 · 위험만) · 툴팁(값의 출처 · 사유). */
export interface Bit {
  text: string;
  tone?: Tone;
  strong?: boolean;
  hint?: string | null;
}

/** 머리 아래 네 칸 하나 — 값이 없으면 `why`(서버 사유)를 값 자리에. */
export interface Cell {
  label: string;
  value: string | null;
  sub?: string | null;
  why?: string | null;
  hint?: string | null;
  tone?: Tone;
}

const trimDot = (s: string) => s.replace(/[.。]\s*$/, '');
/** 제목 판정(서버 `tone`) — 분석 화면 뉴스 칸과 같은 말. */
const TONE_WORD: Readonly<Record<'GOOD' | 'BAD' | 'NEUTRAL', string>> = { GOOD: '호재', BAD: '악재', NEUTRAL: '중립' };

// ── 오늘 줄 ──

/** 알림 종류 말의 머리(괄호 · 긴 설명 빼고). */
function alertWord(kind: string): string {
  return headClause(say('alertKind', kind, kind)).head.replace(/\s*\(.*\)\s*$/, '');
}

/**
 * 오늘 줄 — 자리가 먼저 놓는 사실(진입가까지 · AI 최종 등) + 실적 D-n(서버 일정) + 오늘 알림(그 종목의 알림 묶음, 시장 현지 날짜) + 뉴스
 * 판정(서버 `news_activity` 최근 창). 모르는 칸은 빼지 않고 사유를 툴팁에.
 */
export function todayBits(input: {
  lead?: readonly Bit[];
  earnings: EarningsEvents | null | undefined;
  alerts: readonly AlertGroup[];
  activity: NewsActivity | null;
  activityWhy: string | null;
  /** 시장 현지 날짜 "YYYY-MM-DD" — 오늘 알림만 고른다. */
  day: string;
  dayOf: (iso: string) => string;
  nowMs: number;
}): Bit[] {
  const out: Bit[] = [...(input.lead ?? [])];
  const n = input.earnings?.next ?? null;
  if (n) {
    const when = n.days === 0 ? '오늘' : n.days === 1 ? '내일' : `${n.date.slice(5)}${n.estimated ? ' 추정' : ''} · D-${n.days}`;
    const hour = n.hour === 'UNKNOWN' ? '' : ` ${n.hour_text}`;
    out.push({ text: `실적 ${when}${n.days <= 1 ? hour : ''}`, strong: n.days <= 1, hint: earningsSource(n.source) });
    if (n.days <= 1) {
      const est = [n.eps_estimate !== null ? `EPS 예상 ${epsText(n.eps_estimate)}` : null, n.revenue_estimate !== null ? `매출 예상 ${revenueText(n.revenue_estimate)}` : null].filter(Boolean);
      if (est.length) out.push({ text: est.join(' · ') });
    }
  }
  const today = input.alerts.filter((g) => g.last_at !== null && input.dayOf(g.last_at) === input.day && !g.muted);
  for (const g of today.slice(0, 2)) {
    out.push({
      text: `${alertWord(g.kind)} ${kstHm(g.last_at!, input.nowMs)}`,
      tone: g.kind === 'NEAR_STOP' || g.kind === 'ADVERSE_FILING' || g.kind === 'ADVERSE_ACTION' ? 'down' : null,
      hint: g.members[0]?.text ?? null,
    });
  }
  const a = input.activity;
  if (a && a.tone) {
    out.push({
      text: `뉴스 최근 ${a.recent_days ?? '—'}일 ${TONE_WORD[a.tone]}`,
      tone: a.tone === 'GOOD' ? 'up' : a.tone === 'BAD' ? 'down' : null,
      hint: `호재 ${a.recent.good ?? '—'} · 악재 ${a.recent.bad ?? '—'} · 중립 ${a.recent.neutral ?? '—'}`,
    });
  } else if (a || input.activityWhy) {
    out.push({ text: '뉴스 판정 없음', hint: a?.blank_reason ?? input.activityWhy });
  }
  return out;
}

// ── 소식: 실적 네 칸 ──

const SOURCE_WORD: Readonly<Record<string, string>> = {
  FINNHUB_CALENDAR: 'Finnhub 실적 일정',
  DART_IR: 'DART 기업설명회(IR) 공시',
  KR_PERIODIC_PATTERN: '정기보고서 제출 패턴 추정',
  KR_PERIODIC_DEADLINE: '정기보고서 법정 기한 추정',
  DART_PRELIMINARY: 'DART 잠정실적 공시',
  KR_PRELIMINARY_PATTERN: '잠정실적 접수 패턴 추정',
};

export function earningsSource(code: string): string {
  return SOURCE_WORD[code] ?? code;
}

/** EPS — 서버 값의 소수 넷째 자리까지(뒤 0 은 뺀다). */
export function epsText(v: number): string {
  const s = v.toFixed(4).replace(/0+$/, '').replace(/\.$/, '');
  return v < 0 ? `−${s.slice(1)}` : s;
}

/** 매출 — 미장 USD(십억 = B · 백만 = M). */
export function revenueText(v: number): string {
  const abs = Math.abs(v);
  return abs >= 1e9 ? `$${(v / 1e9).toFixed(2)}B` : abs >= 1e6 ? `$${(v / 1e6).toFixed(1)}M` : `$${v.toLocaleString('en-US')}`;
}

const pctText = (v: number) => `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v).toFixed(1)}%`;

export interface EarningsView {
  cells: Cell[];
  /** 출처 한 줄(일정 원천 · 읽은 날 · 오래됨 · 원천 문제). */
  basis: string | null;
  /** 빈 칸 사유를 묶은 한 줄 — "시점 · EPS 예상: 사유 / 매출 예상: 사유". */
  blanks: string | null;
  /** 지난 분기 서프라이즈 · 추정치 수정(서버 값) 한 줄씩. */
  history: string[];
}

/**
 * 실적 네 칸(다음 실적 + D-n · 장전/장후 · EPS 예상 · 매출 예상) — `earnings_events`(서버). 값이 없으면 칸은 "—", 사유는 묶어서 한 줄.
 * `ev === undefined` = 실적 일정 칸이 없는 옛 서버.
 */
export function earningsView(ev: EarningsEvents | null | undefined, why: string | null | undefined): EarningsView {
  const dash = (label: string): Cell => ({ label, value: null, why: '—' });
  const labels = ['다음 실적', '시점', 'EPS 예상', '매출 예상'];
  if (ev === undefined) return { cells: labels.map(dash), basis: null, blanks: '실적 일정: 이 서버 판본은 실적 일정 칸을 싣지 않음', history: [] };
  if (ev === null) return { cells: labels.map(dash), basis: null, blanks: `실적 일정: ${trimDot(why ?? '서버가 실적 일정도 사유도 보내지 않음')}`, history: [] };
  const n = ev.next;
  const rows: [string, string][] = [];
  const cells: Cell[] = [];
  if (n === null) {
    cells.push(...labels.map(dash));
    rows.push([labels.join(' · '), trimDot(ev.next_blank_reason ?? '예정된 실적 일정 없음')]);
  } else {
    cells.push({
      label: '다음 실적',
      value: n.days === 0 ? '오늘' : n.date.slice(5),
      sub: n.days === 0 ? null : `${n.estimated ? '추정 · ' : ''}D-${n.days}`,
      hint: [earningsSource(n.source), n.fiscal ? `회계 분기 ${n.fiscal}` : null, n.detail].filter(Boolean).join(' · ') || null,
    });
    if (n.hour === 'UNKNOWN') {
      cells.push(dash('시점'));
      rows.push(['시점', n.estimated ? '추정 날짜 — 발표 시각 없음' : '발표 시각 미정']);
    } else cells.push({ label: '시점', value: n.hour_text });
    if (n.eps_estimate !== null) cells.push({ label: 'EPS 예상', value: epsText(n.eps_estimate) });
    else {
      cells.push(dash('EPS 예상'));
      rows.push(['EPS 예상', trimDot(n.eps_estimate_blank_reason ?? '일정 행에 EPS 컨센서스 없음')]);
    }
    if (n.revenue_estimate !== null) cells.push({ label: '매출 예상', value: revenueText(n.revenue_estimate) });
    else {
      cells.push(dash('매출 예상'));
      rows.push(['매출 예상', trimDot(n.revenue_estimate_blank_reason ?? '일정 행에 매출 컨센서스 없음')]);
    }
  }
  const history: string[] = [];
  const surprises = ev.reported.filter((q) => q.surprise_pct !== null);
  if (surprises.length) history.push(`EPS 서프라이즈 최근 ${surprises.length}분기 ${surprises.map((q) => pctText(q.surprise_pct!)).join(' · ')}`);
  else rows.push(['지난 분기 서프라이즈', trimDot(ev.reported_at_blank_reason ?? '저장된 분기 실적 행 없음')]);
  const eps = ev.revisions.filter((r) => r.eps_estimate !== null);
  if (eps.length >= 2) {
    const first = eps[0];
    const last = eps[eps.length - 1];
    history.push(`EPS 추정 ${epsText(first.eps_estimate!)} → ${epsText(last.eps_estimate!)} (${first.read_day.slice(5)} → ${last.read_day.slice(5)} · ${eps.length}회 읽음)`);
  } else if (n !== null && n.source === 'FINNHUB_CALENDAR') rows.push(['추정치 수정', eps.length === 1 ? '추정치를 한 번만 읽음' : '저장된 추정치 읽기 없음']);
  // O-17b: 지난 반응 위험 · 규칙 기대치 — 서버 말 그대로(두 시장 같은 줄, 관문 아님).
  const x = ev.expectation;
  if (x) {
    if (x.reaction_words) history.push(x.reaction_words);
    else if (x.reaction_blank) rows.push(['지난 실적 반응', trimDot(x.reaction_blank)]);
    history.push(`${x.rule_verdict}${x.rule_reasons.length ? ` — ${x.rule_reasons.join(' · ')}` : ''}`);
    if (x.sector_words) history.push(x.sector_words);
    else if (x.sector_blank) rows.push(['같은 업종 이번 시즌', trimDot(x.sector_blank)]);
  }
  const by = new Map<string, string[]>();
  for (const [label, w] of rows) by.set(w, [...(by.get(w) ?? []), label]);
  const basis = [
    n ? earningsSource(n.source) : null,
    `${ev.read_day.slice(5)} 읽음`,
    ev.stale ? `읽은 지 ${ev.stale_after_days}일 넘음` : null,
    ev.source_problem ? `원천 ${ev.source_problem}` : null,
  ]
    .filter(Boolean)
    .join(' · ');
  return {
    cells,
    basis,
    blanks: by.size ? [...by].map(([w, ls]) => `${ls.join(' · ')}: ${w}`).join(' / ') : null,
    history,
  };
}

// ── 소식: 목표가 · 의견 ──

export interface TargetView {
  label: '목표가' | '의견';
  main: string | null;
  vs: { text: string; tone: Tone } | null;
  sub: string | null;
  why: string | null;
}

type Row = Record<string, unknown>;
const asObj = (v: unknown): Row | null => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Row) : null);
const rowsOf = (v: unknown): Row[] => (Array.isArray(v) ? v.filter((r): r is Row => typeof r === 'object' && r !== null) : []);
const n = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) ? v : null);
const s = (v: unknown): string | null => (typeof v === 'string' && v ? v : null);
const won = (v: number) => priceText(String(Math.round(v)));
const md = (v: unknown) => (s(v) ? String(v).slice(5) : '—');

/** 목표가(국장 — 평균 · 중앙 · 표본 · 범위 · 최근 의견) · 의견(미장 — 추천 수). 값은 서버 컨센서스 구획 그대로, 현재가 대비만 산수. */
export function targetView(block: Block | null, market: 'KR' | 'US', mark: string | null): TargetView {
  const label = market === 'US' ? '의견' : '목표가';
  const c = asObj(block?.value);
  if (block === null) return { label, main: null, vs: null, sub: null, why: '서버가 컨센서스 구획을 싣지 않음' };
  if (c === null) return { label, main: null, vs: null, sub: null, why: block.blank_reason ?? block.note ?? '컨센서스 값 없음' };
  const avg = n(c.target_price_avg);
  const m = mark !== null && Number.isFinite(Number(mark)) && Number(mark) > 0 ? Number(mark) : null;
  const ops = rowsOf(c.opinions);
  const latest = ops[0] ? [`최근 ${s(ops[0].firm) ?? '—'}`, s(ops[0].opinion), n(ops[0].target_price) !== null ? won(n(ops[0].target_price)!) : null, ops[0].date ? md(ops[0].date) : null].filter(Boolean).join(' ') : null;
  // 서버가 가격 기준이 바뀐(분할 · 무상 · 유상증자 전) 목표가를 요약에서 뺀 수(O-26) — 화면은 그 사실만 적는다.
  const moved = n(c.target_basis_moved_count);
  const movedNote = moved !== null && moved > 0 ? `가격 기준 바뀐 목표가 ${moved}곳 제외(분할 · 증자 전 의견)` : null;
  if (avg !== null) {
    const med = n(c.target_price_median);
    const hi = n(c.target_price_high);
    const lo = n(c.target_price_low);
    const sub = [
      n(c.target_price_sample) !== null ? `${c.target_price_sample}곳` : null,
      c.target_oldest_date || c.target_latest_date ? `${md(c.target_oldest_date)} ~ ${md(c.target_latest_date)}` : null,
      hi !== null ? `최고 ${won(hi)}` : null,
      lo !== null ? `최저 ${won(lo)}` : null,
      latest,
      movedNote,
    ]
      .filter(Boolean)
      .join(' · ');
    const diff = m !== null ? ((avg - m) / m) * 100 : null;
    return {
      label,
      main: `평균 ${won(avg)}${med !== null ? ` · 중앙 ${won(med)}` : ''}`,
      vs: diff !== null ? { text: `현재가 대비 ${pctText(diff)}`, tone: diff > 0 ? 'up' : diff < 0 ? 'down' : null } : null,
      sub: sub || null,
      why: null,
    };
  }
  const recs = rowsOf(c.recommendations);
  if (recs.length) {
    const r = recs[0];
    const keys = ['strong_buy', 'buy', 'hold', 'sell', 'strong_sell'] as const;
    return {
      label,
      main: keys.map((k) => `${say('recommendation', k)} ${n(r[k]) ?? 0}`).join(' · '),
      vs: null,
      sub: [`애널리스트 의견 수 · ${String(r.period ?? '—').slice(0, 7)}`, block.note ? headClause(block.note).head : null].filter(Boolean).join(' · '),
      why: null,
    };
  }
  if (ops.length) return { label, main: `${n(c.firm_count) ?? ops.length}곳${latest ? ` · ${latest}` : ''}`, vs: null, sub: [movedNote, block.note ? headClause(block.note).head : null].filter(Boolean).join(' · ') || null, why: null };
  return { label, main: null, vs: null, sub: null, why: block.blank_reason ?? block.note ?? '목표가 · 의견 행 없음' };
}

// ── 소식: 공시 · 기사 한 목록 ──

export interface FeedItem {
  key: string;
  /** 공시 = DART · SEC, 기사 = 기사. */
  kind: string;
  title: string;
  at: string | null;
  meta: string;
  judge: string | null;
  judgeSub: string | null;
  tone: Tone;
  hint: string | null;
  href: string | null;
}

const EFFECT_WORD: Readonly<Record<string, string>> = {
  CATALYST: '촉매(기록)',
  BLOCKS_ENTRY: '신규 매수 차단',
  EXITS: '보유 청산',
  FREEZES: '불타기 동결',
  WARNS: '경고(기록)',
};
const RISK_WORD: Readonly<Record<string, string>> = { RISK: '위험', CAUTION: '주의', INFO: '정보' };

function stripTags(t: string | null): string {
  return (t ?? '').replace(/<[^>]+>/g, '').replace(/&amp;/g, '&').replace(/&quot;/g, '"').replace(/&#39;/g, "'");
}

function whenOf(r: EventRow): string | null {
  return r.at ?? (r.filed_date ? `${r.filed_date}T00:00:00Z` : r.date ? `${r.date}T00:00:00Z` : null);
}

function hostOf(url: string | null): string | null {
  if (!url) return null;
  try {
    return new URL(url).host.replace(/^www\./, '');
  } catch {
    return null;
  }
}

function filingItem(r: EventRow, market: 'KR' | 'US', nowMs: number): FeedItem {
  const at = whenOf(r);
  const effects = (r.kernel?.effects ?? []).filter((e) => EFFECT_WORD[e]);
  const risk = r.classification?.risk_level ? (RISK_WORD[r.classification.risk_level] ?? null) : null;
  // O-30c: 폴이 읽은 주당 현금 대가(현금 합병 · 현금 상폐) — 분석 페이지 공시 목록과 같은 문장(서버 값 그대로).
  const cash = disclosureCashText(r.kernel);
  return {
    key: `f:${r.id}`,
    kind: market === 'US' ? 'SEC' : 'DART',
    title: [stripTags(r.title) || '제목 없음', cash].filter(Boolean).join(' · '),
    at,
    meta: r.at ? kstHm(r.at, nowMs) : r.filed_date ? tradeDay(r.filed_date) : r.date ? tradeDay(r.date) : '날짜 없음',
    judge: risk ?? (effects[0] ? EFFECT_WORD[effects[0]] : null),
    judgeSub: risk && effects[0] ? EFFECT_WORD[effects[0]] : null,
    tone: null,
    hint: [r.classification?.category_label, r.classification?.form_label].filter(Boolean).join(' · ') || null,
    href: r.source?.url ?? null,
  };
}

function newsItem(r: EventRow, nowMs: number): FeedItem {
  const host = r.source?.name ?? hostOf(r.source?.url ?? null);
  return {
    key: `n:${r.id}`,
    kind: '기사',
    title: stripTags(r.title) || '제목 없음',
    at: whenOf(r),
    meta: [host, r.at ? kstHm(r.at, nowMs) : r.date ? tradeDay(r.date) : null].filter(Boolean).join(' · '),
    judge: r.tone ? TONE_WORD[r.tone] : null,
    judgeSub: null,
    tone: r.tone === 'GOOD' ? 'up' : r.tone === 'BAD' ? 'down' : null,
    hint: r.tone_terms && r.tone_terms.length ? `제목 낱말: ${r.tone_terms.join(', ')}` : null,
    href: r.source?.url ?? null,
  };
}

const newestFirst = (a: FeedItem, b: FeedItem) => (b.at ?? '').localeCompare(a.at ?? '');

/** 공시 앞 3 + 기사 앞 5 를 시간순(최근 먼저) 한 목록으로, 나머지는 [더 보기]. 개수 = 서버 `total`. */
export function feedView(news: NewsBody | null, market: 'KR' | 'US', nowMs: number): { first: FeedItem[]; rest: FeedItem[]; filings: number; articles: number } {
  if (news === null) return { first: [], rest: [], filings: 0, articles: 0 };
  const f = news.disclosures.items.map((r) => filingItem(r, market, nowMs));
  const a = news.news.items.map((r) => newsItem(r, nowMs));
  return {
    first: [...f.slice(0, 3), ...a.slice(0, 5)].sort(newestFirst),
    rest: [...f.slice(3), ...a.slice(5)].sort(newestFirst),
    filings: news.disclosures.total,
    articles: news.news.total,
  };
}

// ── AI 판단 ──

/** 한 세션에 이 종목을 물은 답(없으면 실패 문장). */
export interface SessionRead {
  session: string;
  data: AiSelectionData | null;
  error: string | null;
}

export interface HistoryLine {
  session: string;
  verdict: string;
  line: string;
  hint: string | null;
}

export type AiPick =
  | { kind: 'pending' }
  | { kind: 'error'; text: string }
  | {
      kind: 'review';
      session: string;
      row: AiRow;
      setup: AiSetup;
      /** 보유 중 새 셋업 검수 · 진입 때 검수 등 맥락 한 줄(보유만). */
      context: string | null;
      contextShort: string | null;
      history: HistoryLine[];
      /** 이력을 아직 받는 중 · 받지 못한 까닭(판정은 이미 아는 행으로 보인다). */
      historyNote: string | null;
    }
  | { kind: 'none'; head: string; mark: string; lines: { k: string; t: string; hint: string | null }[]; history: HistoryLine[] };

function rowOf(d: AiSelectionData | null): AiRow | null {
  return d && d.rows.length ? d.rows[0] : null;
}

/** 세션 한 줄의 판정 — AI 검수(등급 · 순위 · 신뢰) · 규칙 진입 · 없음(서버 말). */
function verdictOf(r: SessionRead, entryDay: string | null): HistoryLine {
  const day = r.session.slice(5);
  const entry = entryDay !== null && r.session === entryDay ? '진입 세션 · ' : '';
  if (r.data === null) return { session: day, verdict: '못 읽음', line: `${entry}${r.error ?? '답 없음'}`, hint: null };
  const row = rowOf(r.data);
  if (row === null) return { session: day, verdict: '없음', line: `${entry}${r.data.absent ?? r.data.run_blank_reason ?? r.data.blank_reason ?? '이 세션 장부에 이 종목 없음'}`, hint: null };
  const reviewed = [row.lead, ...row.setups].find((x): x is AiSetup => x !== null && x.ai !== null) ?? null;
  if (reviewed?.ai) {
    const a = reviewed.ai;
    return {
      session: day,
      verdict: `${say('aiVerdict', a.grade)}${a.rank !== null ? ` ${a.rank}위` : ''} · ${say('aiConfidence', a.confidence)}`,
      line: `${entry}${a.one_line ?? a.one_line_blank_reason ?? '한 줄 없음'}`,
      hint: `${setupText(reviewed)}${reviewed.entry ? ` · 진입 ${priceText(reviewed.entry)}` : ''}`,
    };
  }
  const rule = row.setups.find((x) => x.rule_entry) ?? null;
  if (rule) return { session: day, verdict: '규칙', line: `${entry}${rule.observe?.text ?? 'AI 판정 없이 규칙대로'}`, hint: setupText(rule) };
  const lead = row.lead ?? row.setups.find((x) => x.setup !== null) ?? row.setups[0] ?? null;
  const why = lead?.observe?.text ?? row.observe?.text ?? r.data.run_blank_reason ?? '판정 없음';
  return { session: day, verdict: '없음', line: `${entry}${why}`, hint: lead ? setupText(lead) : null };
}

/**
 * 이 종목의 AI 판단 — 받은 세션 답(최근 먼저)에서 가장 최근 검수를 고른다. 후보는 `prefer`(그 세션 · 고른 셋업)를 앞세운다. 보유 로트는
 * 진입 세션(`entryDay`)과 비교해 맥락을 단다: 진입 세션의 검수면 "진입 때 검수", 뒤 세션의 검수면 "보유 중 새 셋업 검수"(진입 세션에
 * 검수가 없었으면 그렇다고). 검수가 하나도 없으면 진입 세션(없으면 최근 세션)의 서버 말 그대로 — 규칙 진입이면 "AI 판정 없이 규칙 진입".
 */
export function pickAi(
  reads: readonly SessionRead[],
  opts: {
    pending: boolean;
    held: boolean;
    entryDay: string | null;
    /** 후보 화면이 고른 세션 · 셋업 — 화면이 이미 가진 행 · 셋업이면 세션 답을 기다리지 않는다(이력만 뒤따른다). */
    prefer?: { session: string; setupKey: string; row?: AiRow | null; setup?: AiSetup | null } | null;
    /** 기본 세션 답을 받지 못한 까닭. */
    error?: string | null;
  },
): AiPick {
  const sorted = [...new Map(reads.map((r) => [r.session, r])).values()].sort((a, b) => b.session.localeCompare(a.session));
  const history = sorted.map((r) => verdictOf(r, opts.held ? opts.entryDay : null));
  const historyNote = sorted.length ? (opts.pending ? '이전 세션 받는 중' : null) : opts.pending ? '이력 받는 중' : opts.error ? `이력을 받지 못함 — ${opts.error}` : null;
  if (opts.prefer) {
    const r = sorted.find((x) => x.session === opts.prefer!.session);
    const row = rowOf(r?.data ?? null) ?? opts.prefer.row ?? null;
    const setup = row?.setups.find((x) => x.key === opts.prefer!.setupKey) ?? opts.prefer.setup ?? null;
    if (row && setup) return { kind: 'review', session: opts.prefer.session, row, setup, context: null, contextShort: null, history, historyNote };
  }
  if (!sorted.length) return opts.pending ? { kind: 'pending' } : { kind: 'error', text: opts.error ?? 'AI 선정 장부를 읽지 못함' };
  const entryRead = opts.entryDay ? (sorted.find((r) => r.session === opts.entryDay) ?? null) : null;
  const entryRow = rowOf(entryRead?.data ?? null);
  const entryReviewed = entryRow ? entryRow.setups.some((x) => x.ai !== null) : false;
  for (const r of sorted) {
    const row = rowOf(r.data);
    if (!row) continue;
    const setup = (row.lead?.ai ? row.lead : null) ?? row.setups.find((x) => x.ai !== null) ?? null;
    if (!setup) continue;
    let context: string | null = null;
    let contextShort: string | null = null;
    if (opts.held && opts.entryDay) {
      if (r.session === opts.entryDay) {
        context = `진입 때 검수 — ${opts.entryDay.slice(5)} 진입 세션`;
        contextShort = '진입 때';
      } else if (r.session > opts.entryDay) {
        const lot = `지금 로트(${opts.entryDay.slice(5)} 진입)`;
        const atEntry = entryReviewed ? '' : entryRead !== null && entryRead.data === null ? ` — ${lot}의 진입 세션은 읽지 못함` : entryRead !== null ? ` — ${lot}는 AI 검수 없음` : '';
        context = `보유 중 새 셋업 검수(${setupText(setup)}${setup.entry ? ` · 진입 ${priceText(setup.entry)}` : ''})${atEntry}`;
        contextShort = '새 셋업';
      }
    }
    return { kind: 'review', session: r.session, row, setup, context, contextShort, history, historyNote };
  }
  if (opts.pending) return { kind: 'pending' };
  // 검수를 못 찾았는데 읽지 못한 세션이 있으면 "판정 없음"이라 하지 않는다 — 그 세션을 못 읽었다고(모름은 모름).
  const failed = sorted.find((r) => r.data === null);
  if (failed) return { kind: 'error', text: `${failed.session.slice(5)} 세션 AI 판정을 읽지 못함 — ${failed.error ?? '답 없음'}` };
  const base = (opts.held && entryRead) || sorted[0];
  const baseRow = rowOf(base.data);
  const rule = baseRow?.setups.find((x) => x.rule_entry) ?? null;
  const head = opts.held && rule ? 'AI 판정 없이 규칙 진입' : 'AI 판정 없음';
  const lines: { k: string; t: string; hint: string | null }[] = [];
  const lineOf = (r: SessionRead, label: string) => {
    const h = verdictOf(r, null);
    lines.push({ k: label, t: h.line, hint: h.hint });
  };
  if (opts.held && entryRead) lineOf(entryRead, `${entryRead.session.slice(5)} 진입`);
  if (sorted[0] !== base || !lines.length) lineOf(sorted[0], sorted[0].session.slice(5));
  return { kind: 'none', head, mark: rule && opts.held ? '규칙 진입' : '없음', lines, history };
}

/** 정보 탭 맨 위 AI 한 줄 · 탭 표지. */
export function aiLink(pick: AiPick, detail: AiSelectionDetail | null): { ctx: string | null; verdict: string; conf: string | null; line: string; mark: string } {
  switch (pick.kind) {
    case 'pending':
      return { ctx: null, verdict: 'AI 판단', conf: null, line: '받는 중', mark: '' };
    case 'error':
      return { ctx: null, verdict: 'AI 판단', conf: null, line: pick.text, mark: '' };
    case 'none':
      return { ctx: null, verdict: pick.head, conf: null, line: pick.lines[0]?.t ?? '', mark: pick.mark };
    case 'review': {
      const rv = detail?.review ?? null;
      const a = pick.setup.ai;
      const grade = rv?.grade ?? a?.grade ?? null;
      const rank = rv?.rank ?? a?.rank ?? null;
      const conf = rv?.confidence ?? a?.confidence ?? null;
      const word = grade ? `${say('aiVerdict', grade)}${rank !== null ? ` ${rank}위` : ''}` : '판정 없음';
      return {
        ctx: pick.contextShort,
        verdict: `AI ${word}`,
        conf: conf ? `신뢰 ${say('aiConfidence', conf)}` : null,
        line: rv?.one_line ?? a?.one_line ?? detail?.review_blank_reason ?? pick.setup.observe?.text ?? '',
        mark: word,
      };
    }
  }
}

/** 조정 네 칸(진입 E · 무효 X · 손절 H · 목표) — 지금 → AI 뒤(옮긴 칸만), 서버 값 그대로. */
export function adjustCells(d: AiSelectionDetail): { label: string; before: string; after: string | null; changed: boolean }[] {
  const sc = d.scenario;
  const b = sc.before;
  const a = sc.after;
  const one = (v: string | null) => (v === null ? '—' : priceText(v));
  const many = (v: readonly string[]) => (v.length ? v.map((x) => priceText(x)).join(' · ') : '없음');
  const moved = (k: string) => a !== null && sc.changed.includes(k);
  return [
    { label: '진입 E', before: one(b.entry), after: moved('entry') ? one(a!.entry) : null, changed: moved('entry') },
    { label: '무효 X', before: one(b.invalidation), after: moved('invalidation') ? one(a!.invalidation) : null, changed: moved('invalidation') },
    { label: '손절 H', before: one(b.stop), after: moved('stop') ? one(a!.stop) : null, changed: moved('stop') },
    { label: '목표', before: many(b.targets), after: moved('targets') ? many(a!.targets) : null, changed: moved('targets') },
  ];
}
