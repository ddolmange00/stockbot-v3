/**
 * 자동매매 › 포트폴리오의 보유 목록 + 고른 종목 상세(정민님 10-22 — "보유 · 주문 표가 셋으로 나뉘어 같은 종목을 되풀이", 계좌마다 표 하나;
 * DESK-1101 §5-5 시안 B — 목록은 종목 · 수량 · 평단 · 현재가 · 평가금액 · 평가손익 · 수익률 · 비중, 나머지 칸은 고른 종목 상세).
 * 원천 셋을 로트(`position_id`) 한 줄로 잇는다 — 값은 서버 것 그대로, 여기서는 줄을 잇고 칸 글자를 고를 뿐이다:
 * - `ui.runtime_portfolio.v1` holdings — 로트 · 수량 · 평단(체결 전이면 진입 지정가) · 러너 기준가 · 손절 · 무효선 · 손절 상향 · 익절선, 그리고
 *   평가손익 · 수익률 · 평가금액 = 그 종목의 계좌 손익 묶음 행(`pnl_row`, 10-28 — 보유수량 × 기준가 − 매입금액: 위 칸 평가손익과 같은 값의
 *   행, 같은 종목의 첫 보유 로트에만). 러너 로트의 수수료 뺀 손익은 툴팁 둘째 줄.
 * - `ui.portfolio_risk.v1` holdings — 종목(`instrument_id`)의 평가 비중(평가액 ÷ 평가된 보유 합) · 오늘 % · 지수 대비 · 섹터 대비 · 베타.
 *   한 종목에 로트가 여럿이면 첫 보유 로트 줄에만(같은 사실을 두 번 보이지 않는다).
 * - `ui.scenario_board.v1?rows=LOT` — 로트의 다음 주문(계획 · 걸린 사다리 다리 · 불타기 · 본진입)과 체결 전 로트의 진입 지정가까지 거리(서버 bp).
 * - 증권사 잔고 행(`holdings[].broker`, 정민님 10-22 — "주문 들어간 평단이라던가 실제 손익 그런 거 그냥 호출해서") — 그 종목을 든 로트가
 *   하나면 수량 · 평단을 증권사 값으로 보인다(러너 값은 툴팁).
 * 체결 전 로트(서버 `held = false`)는 손익 칸을 비운다 — 수량 0 인 로트에 평가가 실려 와도 보이지 않는다(그 값은 보유가 아니다).
 * 정렬: 보유(평가 비중 큰 순 · 비중 없으면 뒤, 같으면 서버 순서) → 체결 전 로트(서버 순서).
 */
import { NO_REASON, headClause } from '../../blank';
import type { BrokerHolding, HoldingRow, RiskBudgetPosition } from '../../data/runtime';
import type { PortfolioRiskData, RiskHolding } from '../../data/portfolioRisk';
import type { BoardLeg, BoardLot, ScenarioBoardData } from '../../data/scenarioBoard';
import { bpText, rText } from '../../data/valuation';
import { kstHm, kstStamp, signed } from '../../format';
import { say } from '../../glossary';
import { reasonByCode } from '../../reasons.svelte';
import type { Fact } from '../../widgets/FactList.svelte';
import { priceText } from '../analysis/view';
import { shareText } from './ledger';
import { decimalDirection, extendedSession, markCell, notHeld, notHeldNote, raiseCell, tpCell } from './view';

/** O-27: 서버가 문장을 주지 않은 무효선 없음 로트(미장 새 판)의 문장 — 서버의 `x_close_break_note` 와 같음. */
const NO_X_CLOSE = '무효선 없음 — 손절선만(미장)';

export type Dir = 'up' | 'down' | 'flat' | null;

export interface Cell {
  text: string;
  tip: string | null;
}

export interface DirCell extends Cell {
  dir: Dir;
}

export interface HoldingLine {
  key: string;
  positionId: string;
  instrumentId: string;
  name: string;
  code: string | null;
  /** 이름 밑 작은 글자 — 섹터 · 슬리브(값이 있는 것만). */
  meta: string;
  /** 이름 툴팁 — 전략 · 패키지 버전(시나리오 id 는 보이지 않는다 — 정민님 10-22). */
  nameTip: string;
  /** 전략 한국어 이름표(용어집 `strategy` — 이름 밑 작은 글자, DESK-1101 §5-5 시안 B). */
  strategy: string;
  held: boolean;
  status: Cell & { tone: 'held' | 'wait' | 'check' };
  qty: Cell;
  /** 보유 = 평단, 체결 전 = 진입 지정가(`limit`). */
  price: Cell & { limit: boolean };
  mark: Cell & { stale: boolean; age: string | null };
  /** 보유만 — 평가손익 · 수익률(증권사 값, 없으면 러너 값 — 청산 수수료 뺌 · 원가 대비). */
  pnl: DirCell;
  pnlPct: DirCell;
  /** 보유만 — 평가금액(증권사 값, 없으면 러너 평가액). */
  evalAmt: Cell;
  /** 평단 · 손익이 어디 값인가 — broker = 증권사 잔고 행, runner = 러너 로트. */
  source: 'broker' | 'runner';
  /** 이 줄의 증권사 잔고 행(포지션 창에 넘긴다) — 없으면 null + `brokerWhy`. */
  broker: BrokerHolding | null;
  brokerWhy: string | null;
  /** 체결 전만 — 진입 지정가까지(서버 bp). 보유 줄은 null. */
  entryGap: Cell | null;
  today: DirCell & { sub: string | null };
  vsIndex: DirCell;
  vsSector: DirCell;
  beta: Cell;
  stop: Cell;
  /** 보유만 — 손절까지(서버 손절가 · 현재가 두 값의 표시 비율, 현재가 대비 · 음수 = 손절이 아래). */
  toStop: Cell;
  /** 다음 주문 — 계획 · 걸린 다리 한 줄씩. */
  next: { lines: string[]; tip: string | null };
  weight: Cell;
  weightBp: number | null;
  /** 이 줄의 서버 로트 행 · 시나리오 보드 로트(오른쪽 상세의 가격 축 · 보유 기록이 읽는다 — 고를 때 다시 묻지 않는다). */
  row: HoldingRow;
  lot: BoardLot | null;
  /** 보드 로트가 없을 때의 까닭. */
  lotWhy: string | null;
}

const EMPTY: Cell = { text: '', tip: null };
const EMPTY_DIR: DirCell = { text: '', tip: null, dir: null };

/** 다리의 결말(서버 `state`, O-24) — 옛 서버(`state` 없음)는 리듀서 상태에서 같은 뜻만 옮긴다(REAPED 는 결말을 가를 칸이 없어 리듀서 말 그대로). */
function legStateOf(x: BoardLeg): string | null {
  if (x.state) return x.state;
  return ({ PLANNED: 'PLANNED', WORKING: 'WORKING', CANCEL_PENDING: 'CANCELLING', FILLED: 'FILLED', DISCARDED: 'DISCARDED' } as Record<string, string>)[x.status] ?? null;
}

/** 다리가 다음 주문인가 — 대기 · 걸림 · 만료 뒤 다시 걸 다리. */
function legAhead(x: BoardLeg): boolean {
  const st = legStateOf(x);
  return st === 'PLANNED' || st === 'WORKING' || st === 'CARRIED';
}

/** 끝난 까닭 코드의 한국어(사유 사전 — 사다리 · 집행(주문 전 검사) 소유 먼저, 없으면 철자가 하나인 소유) — 사전 전 · 없는 코드는 코드 그대로. */
function causeKo(code: string): string {
  // `CODE: 원문`(O-30 `PREFLIGHT_UNOBSERVED: …`, 거래처 `PERMANENT_REJECT: …`)은 머리 코드로 찾고 원문을 붙인다.
  const cut = code.indexOf(':');
  const head = cut < 0 ? code : code.slice(0, cut).trim();
  const detail = cut < 0 ? '' : code.slice(cut + 1).trim();
  const ko = (reasonByCode(head, ['ladder', 'exec']) ?? reasonByCode(head))?.ko;
  return ko ? `${ko}${detail ? ` — ${detail}` : ''}` : code;
}

/**
 * 다리 한 칸의 짧은 말(축 이름표)과 툴팁(O-24, 정민님 11-04 "눌림매수인데 왜 분할 진입 계획이 없지?") — 서버 값만 잇는다: 대기 · 걸림 · 만료(다시 걺 시각 =
 * 서버가 달력에서 읽은 다음 세션 시작) · 체결 · 취소(까닭) · 손절선 아래로 거둠 · 폐기. 보낸 날 · 끝난 시각 · 까닭 문장은 툴팁.
 */
export function legWords(x: BoardLeg): { short: string; tip: string } {
  const st = legStateOf(x);
  // O-24b: 주문 전 검사 · 브로커가 거부한 다리(REJECTED)는 '취소' · '만료'가 아니라 '거부'(그때의 사유면 다음 세션에 다시 걺).
  const refused = x.order_state === 'REJECTED' && (st === 'ENDED' || st === 'CARRIED');
  const base = refused ? '거부' : st ? say('legState', st, st) : say('rungStatus', x.status, x.status);
  const filled = x.filled !== null && Number(x.filled) > 0 && x.filled !== x.qty ? x.filled : null;
  let short = base;
  if (st === 'CARRIED') short = x.rearm_at ? `${base} · ${kstHm(x.rearm_at)} 다시 걺` : `${base} · 다음 세션 다시 걺`;
  else if (st === 'ENDED' && x.ended_cause) short = `${base} · ${causeKo(x.ended_cause)}`;
  else if (st === 'FILLED' && filled) short = `${base} ${priceText(filled)}주`;
  else if (st === 'ENDED' && filled) short = `${base} · ${priceText(filled)}주 체결 뒤`;
  const tip = [
    `${priceText(x.qty)}주 · ${base}${filled ? ` · 체결 ${priceText(filled)}주` : ''}`,
    x.sent_on ? `${x.sent_on} 주문 보냄` : null,
    x.ended_at ? `${kstStamp(x.ended_at)} 주문 끝남${x.order_state ? `(${x.order_state})` : ''}` : null,
    st === 'CARRIED'
      ? `${refused ? '그때의 사유로 거부된 주문' : '당일 주문이 세션 끝에 만료'} — ${x.rearm_at ? `${kstHm(x.rearm_at)} 세션` : '다음 세션'} 첫 시세에 같은 가격 · 수량으로 다시 건다(재무장)`
      : null,
    x.ended_cause ? `${refused ? '거부 사유' : st === 'CARRIED' ? '취소 요청' : '까닭'}: ${causeKo(x.ended_cause)} (${x.ended_cause})` : null,
    st === 'ENDED' && !x.ended_cause && x.why.ended_cause ? x.why.ended_cause : null,
  ].filter((v): v is string => !!v);
  return { short, tip: tip.join('\n') };
}

const numDir = (v: number | null): Dir => (v === null ? null : v > 0 ? 'up' : v < 0 ? 'down' : 'flat');
const plus = (v: string): string => (decimalDirection(v) === 'up' ? `+${priceText(v)}` : priceText(v));
const fixed2 = (v: number) => (v < 0 ? `−${Math.abs(v).toFixed(2)}` : v.toFixed(2));
const pp = (v: number) => `${signed(v)}%p`;

/** 받은 시각부터 지금까지(경과) — "12초 전" · "3분 전" · "2시간 전" · "1일 전". */
export function agoText(iso: string | null, nowMs: number): string | null {
  if (iso === null) return null;
  const sec = Math.max(0, Math.floor((nowMs - Date.parse(iso)) / 1000));
  if (!Number.isFinite(sec)) return null;
  if (sec < 60) return `${sec}초 전`;
  if (sec < 3600) return `${Math.floor(sec / 60)}분 전`;
  if (sec < 86_400) return `${Math.floor(sec / 3600)}시간 전`;
  return `${Math.floor(sec / 86_400)}일 전`;
}

function markOf(h: HoldingRow, nowMs: number): HoldingLine['mark'] {
  const mark = h.valuation?.mark ?? null;
  const c = markCell(mark, nowMs);
  if (mark === null || mark.price === null) return { text: '', tip: c.tip, stale: false, age: null };
  const age = mark.source === 'D1_CLOSE' ? '일봉 종가' : c.stale ? agoText(mark.as_of, nowMs) : (extendedSession(mark) ?? '실시간');
  return { text: priceText(mark.price), tip: c.tip, stale: c.stale, age };
}

function statusOf(h: HoldingRow, held: boolean): HoldingLine['status'] {
  const phase = h.phase && h.phase !== 'OPEN' ? say('positionPhase', h.phase, h.phase) : null;
  if (!held) {
    const n = notHeldNote(h);
    return { text: n.short, tip: [n.tip, phase ? `로트 상태 ${phase}` : null].filter(Boolean).join(' · '), tone: phase ? 'check' : 'wait' };
  }
  return phase ? { text: phase, tip: `로트 상태 ${phase}`, tone: 'check' } : { text: '보유', tip: null, tone: 'held' };
}

function stopOf(h: HoldingRow): Cell {
  const raise = raiseCell(h);
  const tip = [
    h.initial_stop && h.stop && h.initial_stop !== h.stop ? `최초 손절 ${priceText(h.initial_stop)} → 지금 ${priceText(h.stop)}` : h.initial_stop ? `최초 손절 ${priceText(h.initial_stop)}` : null,
    h.x_close_break === false
      ? (h.x_close_break_note ?? NO_X_CLOSE)
      : h.x !== null
        ? `무효선 X ${priceText(h.x)}(종가 판정)`
        : h.x_blank_reason
          ? `무효선 X — ${h.x_blank_reason}`
          : null,
    raise ? `${raise.text}${raise.tip ? ` — ${raise.tip}` : ''}` : null,
  ]
    .filter(Boolean)
    .join('\n');
  if (h.stop === null) return { text: '', tip: tip || '러너 로트에 걸린 손절 없음' };
  return { text: priceText(h.stop), tip: tip || null };
}

/** 손절까지 — (손절 − 현재가) ÷ 현재가 × 100(서버의 로트 손절가 · 기준가를 그대로 나눈 표시 비율, 진입까지와 같은 부호). 보유 로트만. */
function toStopOf(h: HoldingRow, held: boolean): Cell {
  if (!held) return { text: '', tip: '체결 전 — 보유 손절까지 거리 없음' };
  if (h.stop === null) return { text: '', tip: '러너 로트에 걸린 손절 없음' };
  const mark = h.valuation?.mark?.price ?? null;
  if (mark === null) return { text: '', tip: '현재가가 없어 손절까지 거리를 잴 수 없음' };
  const s = Number(h.stop);
  const m = Number(mark);
  if (!Number.isFinite(s) || !Number.isFinite(m) || m <= 0) return { text: '', tip: '현재가 · 손절가를 숫자로 읽지 못함' };
  return { text: `${signed(((s - m) / m) * 100)}%`, tip: `현재가 ${priceText(mark)} → 손절 ${priceText(h.stop)}(현재가 대비)` };
}

function nextOf(h: HoldingRow, lot: BoardLot | null, boardWhy: string | null): HoldingLine['next'] {
  const tp = tpCell(h);
  const legs = (lot?.legs ?? []).filter(legAhead);
  const lines = legs.map((l) => {
    const st = legStateOf(l);
    const tail = st === 'WORKING' ? ' · 걸림' : st === 'CARRIED' ? ` · ${legWords(l).short}` : '';
    return `${say('judgeRungKind', l.kind, l.kind)} ${priceText(l.price)} × ${priceText(l.qty)}${tail}`;
  });
  if (tp && tp.text) lines.push(tp.text);
  const tip = [
    ...legs.map((l) => `${say('judgeRungKind', l.kind, l.kind)} ${priceText(l.price)} · ${legWords(l).tip.split('\n').join(' · ')}`),
    tp?.tip || null,
    lot === null ? `사다리 다리 — ${boardWhy ?? '시나리오 보드에 이 로트 없음'}` : null,
  ].filter((x): x is string => !!x);
  if (lines.length === 0) {
    const why = lot === null ? (boardWhy ?? '시나리오 보드에 이 로트 없음') : '남은 사다리 다리 · 익절선 없음';
    return { lines: [], tip: [why, h.tp_lines_blank_reason].filter(Boolean).join(' · ') || null };
  }
  return { lines, tip: tip.join('\n') || null };
}

/**
 * 포트 위험 칸. `shown` = 이 줄의 현재가 칸 값(포트폴리오 답의 기준가) — 포트 위험 답은 따로 계산 · 보관돼 다른 시각의 기준가일 수 있어,
 * 다르면 오늘 % 값 옆에 그 기준가를 적는다(O-26: SHOP 현재가 131.95 @12:49Z 옆 오늘 −18.48 % 는 127.35 @12:24Z 의 값이었음).
 * 오늘 값이 비었고 서버가 직전 세션 값(`prev_session`)을 실었으면 그 값을 날짜와 함께 — 오늘 값처럼 보이지 않게.
 */
function riskCells(r: RiskHolding | null, whyNone: string, d: PortfolioRiskData | null, shown: string | null = null): Pick<HoldingLine, 'today' | 'vsIndex' | 'vsSector' | 'beta' | 'weight' | 'weightBp'> {
  if (r === null) {
    return {
      today: { ...EMPTY_DIR, tip: whyNone, sub: null },
      vsIndex: { ...EMPTY_DIR, tip: whyNone },
      vsSector: { ...EMPTY_DIR, tip: whyNone },
      beta: { ...EMPTY, tip: whyNone },
      weight: { ...EMPTY, tip: whyNone },
      weightBp: null,
    };
  }
  const bench = d?.benchmark.instrument_id ?? '기준 종목';
  const benchToday = d?.strength.benchmark_today_pct ?? null;
  const markAt = r.mark_price !== null ? `기준가 ${priceText(String(r.mark_price))}${r.mark_as_of ? ` · ${kstStamp(r.mark_as_of)}` : ''}` : null;
  const otherMark = r.mark_price !== null && shown !== null && Number(shown) !== r.mark_price;
  const prev = r.prev_session;
  const prevDay = prev ? prev.session.slice(5) : '';
  const prevTip = (todayWhy: string | null, side: string | null): string =>
    prev ? [`직전 세션 ${prev.session} 값${prev.at ? `(${kstStamp(prev.at)} 스윕)` : ''} — 오늘 값 없음: ${todayWhy ?? NO_REASON}`, side, prev.basis].filter(Boolean).join('\n') : (todayWhy ?? NO_REASON);
  const today: HoldingLine['today'] =
    r.today_pct !== null
      ? {
          text: `${signed(r.today_pct)}%${otherMark ? ` · ${priceText(String(r.mark_price))} 기준` : ''}`,
          dir: numDir(r.today_pct),
          tip: [
            `${markAt ?? '러너 기준가'} ÷ 기준 세션 종가${r.base_close !== null ? ` ${priceText(String(r.base_close))}` : ''} − 1`,
            otherMark ? `현재가 칸(${priceText(shown ?? '')})과 다른 시각의 기준가 — 포트 위험 답이 계산된 때의 값` : null,
          ]
            .filter(Boolean)
            .join('\n'),
          sub: otherMark ? markAt : null,
        }
      : prev
        ? { text: `${prevDay} ${signed(prev.today_pct)}%`, dir: numDir(prev.today_pct), tip: prevTip(r.today_pct_blank_reason, null), sub: null }
        : { text: '', dir: null, tip: r.today_pct_blank_reason ?? NO_REASON, sub: null };
  /** 오늘 차이가 비었을 때 직전 세션 차이(날짜를 붙여) — 없으면 null(오늘 사유를 그대로). */
  const prevSide = (v: number | null, ref: number | null, what: string, todayWhy: string | null): DirCell | null =>
    prev && v !== null ? { text: `${prevDay} ${pp(v)}`, dir: numDir(v), tip: prevTip(todayWhy, `${what} ${prev.session} ${ref !== null ? `${signed(ref)}%` : '—'}`) } : null;
  return {
    today,
    vsIndex:
      r.vs_index_pp !== null
        ? { text: pp(r.vs_index_pp), dir: numDir(r.vs_index_pp), tip: `${bench} 오늘 ${benchToday !== null ? `${signed(benchToday)}%` : '—'}` }
        : (prevSide(prev?.vs_index_pp ?? null, prev?.index_today_pct ?? null, bench, r.vs_index_pp_blank_reason) ?? { text: '', dir: null, tip: r.vs_index_pp_blank_reason ?? NO_REASON }),
    vsSector:
      r.vs_sector_pp !== null
        ? {
            text: pp(r.vs_sector_pp),
            dir: numDir(r.vs_sector_pp),
            tip: `${r.sector_name} 오늘 ${r.sector_today_pct !== null ? `${signed(r.sector_today_pct)}%` : '—'}${r.sector_at ? ` · ${kstStamp(r.sector_at)} 수신` : ''}`,
          }
        : (prevSide(prev?.vs_sector_pp ?? null, prev?.sector_today_pct ?? null, r.sector_name, r.vs_sector_pp_blank_reason) ?? { text: '', dir: null, tip: r.vs_sector_pp_blank_reason ?? NO_REASON }),
    beta: {
      text: r.beta !== null ? fixed2(r.beta) : '',
      tip: r.beta === null ? (r.beta_blank_reason ?? NO_REASON) : `표본 ${r.beta_sample ?? '—'}세션 · 지수 상관 ${r.corr_index !== null ? fixed2(r.corr_index) : `없음 — ${r.corr_index_blank_reason ?? NO_REASON}`}`,
    },
    weight: {
      text: r.weight_bp !== null ? shareText(r.weight_bp) : '',
      tip: r.weight_bp === null ? (r.weight_bp_blank_reason ?? NO_REASON) : `평가 비중 — 평가액 ${priceText(String(r.market_value))} ÷ 평가된 보유 합`,
    },
    weightBp: r.weight_bp,
  };
}

/**
 * 한 표의 줄들. `risk` · `board` 가 아직 없거나 읽지 못했으면 null 과 그 까닭(`riskWhy` · `boardWhy` — 칸 툴팁).
 */
export function holdingLines(
  holdings: readonly HoldingRow[],
  risk: PortfolioRiskData | null,
  board: ScenarioBoardData | null,
  why: { risk: string | null; board: string | null },
  nowMs: number,
): HoldingLine[] {
  const riskBy = new Map<string, RiskHolding>();
  for (const r of risk?.holdings ?? []) if (r.held && !riskBy.has(r.instrument_id)) riskBy.set(r.instrument_id, r);
  const excluded = new Map((risk?.excluded ?? []).map((e) => [e.instrument_id, e.reason]));
  const lotBy = new Map<string, BoardLot>();
  for (const r of board?.rows ?? []) if (r.kind === 'LOT') lotBy.set(r.id, r);
  const riskShown = new Set<string>();

  const lines = holdings.map((h, order) => {
    const held = !notHeld(h);
    const lot = lotBy.get(h.position_id) ?? null;
    const boardWhy = board === null ? (why.board ?? '시나리오 보드 받는 중') : null;
    const rr = held && !riskShown.has(h.instrument_id) ? (riskBy.get(h.instrument_id) ?? null) : null;
    if (rr) riskShown.add(h.instrument_id);
    const riskWhy = !held
      ? '체결 전 — 보유가 아님'
      : risk === null
        ? (why.risk ?? '포트 위험 받는 중')
        : riskShown.has(h.instrument_id) && rr === null
          ? '같은 종목의 첫 보유 줄에'
          : (excluded.get(h.instrument_id) ?? '포트 위험 응답에 이 종목 없음');
    const v = h.valuation;
    // 증권사 보유가 로트 자신의 수량보다 많으면 넘는 몫은 직접 보유분 — 증권사 손익은 로트 값이 아님.
    const external = held && h.broker && (h.broker.external_qty ?? 0) > 0 ? h.broker.external_qty : null;
    const b = held && h.broker && (h.broker.lots_of_symbol ?? 1) <= 1 && external === null ? h.broker : null;
    const runnerNote = v?.unrealized_net ? `러너 장부 ${plus(v.unrealized_net)}${v.unrealized_net_bp_of_cost !== null ? ` · ${bpText(v.unrealized_net_bp_of_cost)}` : ''} · 평단 ${priceText(h.avg_price)}(가정 수수료 뺌)` : null;
    const qtyNote = b && b.qty !== null && String(b.qty) !== priceText(h.qty).replace(/,/g, '') ? `증권사 수량 ${b.qty}주 ≠ 러너 ${priceText(h.qty)}주` : null;
    const brokerAge = b?.as_of ? `증권사 잔고 ${kstStamp(b.as_of)} 조회` : '증권사 잔고';
    const manyNote = held && h.broker && (h.broker.lots_of_symbol ?? 1) > 1
      ? `증권사 잔고는 종목 합 — ${h.broker.lots_of_symbol}로트 · ${h.broker.qty ?? '—'}주 · 평단 ${priceText(h.broker.avg_price)}`
      : held && h.broker && external !== null
        ? `증권사 보유 ${h.broker.qty ?? '—'}주 중 ${external}주는 직접 보유분(자동매매 밖) — 로트는 자기 ${priceText(h.qty)}주만 관리 · 평가손익은 종목 합`
        : null;
    // 10-28 한 곳 계산(정민님 — 옛 계산은 지운다): 평가손익 · 수익률 · 평가금액 = 이 종목의 계좌 손익 묶음 행(서버 `pnl_row` — 보유수량 ×
    // 기준가 − 매입금액, 위 칸 평가손익과 같은 정의 · 같은 기준가). 행이 없으면 빈칸 + 서버 사유. 러너 로트의 수수료 뺀 값은 툴팁 둘째 줄.
    const pr = held ? h.pnl_row : null;
    const prWhy = h.pnl_row_blank_reason ?? NO_REASON;
    const pnl: DirCell = !held
      ? EMPTY_DIR
      : pr === null
        ? { ...EMPTY_DIR, tip: prWhy }
        : pr.unrealized !== null
          ? { text: plus(pr.unrealized), dir: decimalDirection(pr.unrealized), tip: [manyNote, qtyNote, runnerNote].filter(Boolean).join('\n') || null }
          : { ...EMPTY_DIR, tip: pr.blank_reason ?? NO_REASON };
    const pnlPct: DirCell = !held
      ? EMPTY_DIR
      : pr === null
        ? { ...EMPTY_DIR, tip: prWhy }
        : pr.unrealized_pct !== null
          ? { text: `${decimalDirection(pr.unrealized_pct) === 'up' ? '+' : ''}${priceText(pr.unrealized_pct)}%`, dir: decimalDirection(pr.unrealized_pct), tip: null }
          : { ...EMPTY_DIR, tip: pr.blank_reason ?? NO_REASON };
    const evalAmt: Cell = !held
      ? EMPTY
      : pr === null
        ? { text: '', tip: prWhy }
        : pr.market_value !== null
          ? { text: priceText(pr.market_value), tip: pr.purchase !== null ? `매입금액 ${priceText(pr.purchase)}` : null }
          : { text: '', tip: pr.blank_reason ?? NO_REASON };
    const entryGap: Cell | null = held
      ? null
      : lot?.entry_distance
        ? { text: bpText(lot.entry_distance.distance_bp) ?? '', tip: `지정가 ${priceText(lot.entry_distance.price)} − 현재가, 현재가 대비(서버) — 음수 = 지정가가 아래` }
        : { text: '', tip: lot ? (lot.entry_distance_blank_reason ?? NO_REASON) : (boardWhy ?? '시나리오 보드에 이 로트 없음') };
    const meta = [rr?.sector_name ?? null, say('sleeve', h.sleeve, h.sleeve)].filter(Boolean).join(' · ');
    return {
      order,
      line: {
        key: h.position_id,
        positionId: h.position_id,
        instrumentId: h.instrument_id,
        name: h.name ?? h.symbol ?? h.instrument_id,
        code: h.symbol,
        meta,
        nameTip: `${say('strategy', h.strategy, h.strategy)} ${h.package_version}`,
        strategy: say('strategy', h.strategy, h.strategy),
        held,
        status: statusOf(h, held),
        // 수량도 증권사 값(FIX-1025 E5 — 계좌 = 증권사 그대로), 러너 장부 수량은 다를 때만 툴팁.
        qty: held
          ? b && b.qty !== null
            ? { text: priceText(String(b.qty)), tip: qtyNote ? `${brokerAge} · ${qtyNote}` : `${brokerAge} 보유수량` }
            : { text: priceText(h.qty), tip: manyNote ?? (h.broker ? null : `러너 장부 수량 — 증권사 잔고 행 ${h.broker_blank_reason ?? NO_REASON}`) }
          : { text: '', tip: '체결 전 — 보유 수량 없음' },
        price: held
          ? b && b.avg_price !== null
            ? { text: priceText(b.avg_price), tip: `${brokerAge} 평단 · 러너 장부 평단 ${priceText(h.avg_price)}`, limit: false }
            : { text: priceText(h.avg_price), tip: [`원가 ${priceText(h.cost_basis)} · 러너 장부`, manyNote, held && !h.broker ? `증권사 잔고 행 — ${h.broker_blank_reason ?? NO_REASON}` : null].filter(Boolean).join('\n'), limit: false }
          : { text: priceText(h.avg_price), tip: '진입 지정가(체결 전 — 평단 아님)', limit: true },
        mark: markOf(h, nowMs),
        pnl,
        pnlPct,
        evalAmt,
        source: b ? 'broker' : 'runner',
        broker: held ? h.broker : null,
        brokerWhy: held ? (h.broker ? null : h.broker_blank_reason) : null,
        entryGap,
        ...riskCells(rr, riskWhy, risk, h.valuation?.mark?.price ?? null),
        stop: stopOf(h),
        toStop: toStopOf(h, held),
        next: nextOf(h, lot, boardWhy),
        row: h,
        lot,
        lotWhy: lot === null ? (boardWhy ?? '시나리오 보드에 이 로트 없음') : null,
      } satisfies HoldingLine,
    };
  });
  return lines
    .sort((a, b) => {
      if (a.line.held !== b.line.held) return a.line.held ? -1 : 1;
      if (a.line.held) {
        const wa = a.line.weightBp;
        const wb = b.line.weightBp;
        if (wa !== wb) return wa === null ? 1 : wb === null ? -1 : wb - wa;
      }
      return a.order - b.order;
    })
    .map((x) => x.line);
}

/** 표 머리 한 줄 — 보유 n · 체결 전 m. */
/**
 * 폰 보유 한 행(정민님 10-26 "모바일은 … 조밀조밀 보여줄 필요가 없을거같다", 10-28 토스 내 주식): 이름 | 평가금액(큰 숫자) · 그 아래
 * 평가손익(수익률)(등락 색), 회색 한 줄 = 수량 · 평단. 평가금액이 없으면 평가손익이 큰 숫자 · 수익률이 작은 줄. 체결 전 로트 = 상태 · 지정가 |
 * 진입까지 거리. 그 밖의 칸은 행을 누르면 여는 시트(HoldingDetail — `axisLevels` · `riskFacts` · `recordFacts`).
 */
export function holdingRow(l: HoldingLine): {
  title: string;
  line: string;
  value: string | null;
  valueTone: 'up' | 'down' | null;
  note: string | null;
  noteTone: 'up' | 'down' | null;
} {
  if (l.held) {
    const dir = l.pnl.dir === 'up' || l.pnl.dir === 'down' ? l.pnl.dir : null;
    const line = `${l.qty.text ? `${l.qty.text}주` : '수량 —'} · 평단 ${l.price.text || '—'}`;
    if (l.evalAmt.text) {
      const pnl = l.pnl.text ? `${l.pnl.text}${l.pnlPct.text ? ` (${l.pnlPct.text})` : ''}` : l.pnlPct.text || null;
      return { title: l.name, line, value: l.evalAmt.text, valueTone: null, note: pnl, noteTone: pnl ? dir : null };
    }
    return { title: l.name, line, value: l.pnl.text || null, valueTone: l.pnl.text ? dir : null, note: l.pnl.text ? l.pnlPct.text || null : null, noteTone: null };
  }
  return { title: l.name, line: `${l.status.text} · 지정가 ${l.price.text || '—'}`, value: l.entryGap?.text || null, valueTone: null, note: l.entryGap?.text ? '진입까지' : null, noteTone: null };
}

// ── 오른쪽 상세(PC) · 아래 시트(폰) — DESK-1101 §5-5 시안 B: 가격 축 하나 + 위험 · 보유 기록. 이미 받은 세 답(로트 행 · 시나리오 보드 로트 ·
//    위험 예산 로트 몫)을 잇기만 한다 — 고를 때 다시 묻지 않고, 가격 · 금액은 서버 값 그대로.

/** 가격 축 한 칸. 위치는 축 위 최소 · 최대 가격 사이 비율(배치일 뿐 값이 아니다 — `view.ts ladder()` 와 같은 규칙). */
export interface AxisLevel {
  key: string;
  /** 같은 가격의 칸은 이름을 합친다(평단 · 진입 등). */
  label: string;
  /** 서버 10진 문자열. */
  price: string;
  /** legoff = 끝난 다리(체결 · 취소 · 폐기 — 흐린 색). */
  tone: 'tp' | 'now' | 'avg' | 'e' | 'leg' | 'legoff' | 'x' | 'h';
  /** 0 = 축 맨 아래(가장 낮은 가격) · 1 = 맨 위. */
  pos: number;
  /** 툴팁 — 그 값의 출처 · 기준. */
  hint: string | null;
}

/** 축에 놓지 못한 가격과 그 까닭(서버 사유) — 축 아래 작은 줄. */
export interface AxisGap {
  label: string;
  why: string;
}

const TONE_ORDER: Record<AxisLevel['tone'], number> = { tp: 0, now: 1, avg: 2, e: 3, leg: 4, legoff: 5, x: 6, h: 7 };

/**
 * 고른 로트의 가격 축 — 익절(TP1 · TP2, 없으면 시나리오 목표) · 현재가 · 평단(체결 전 = 진입 지정가) · 진입 E · 계획한 사다리 다리 전부(수량 ·
 * 결말 — 대기 · 걸림 · 만료(다시 걺 시각) · 체결 · 취소(까닭) · 거둠 · 폐기, O-24) · 무효 X(러너가 종가로 판정하는 선 — 로트 값, 없으면 보드; 툴팁 =
 * 시나리오 X 에서 옮긴 근거 · 최근 판정) · 손절 H(지금 걸린 손절, 없으면 보드). 높은 가격부터. 같은 가격은 한 칸에 이름을 합친다.
 */
export function axisLevels(l: HoldingLine): { levels: AxisLevel[]; gaps: AxisGap[] } {
  const h = l.row;
  const lot = l.lot;
  const lv = lot?.levels ?? null;
  const raw: Omit<AxisLevel, 'pos'>[] = [];
  const gaps: AxisGap[] = [];
  const put = (key: string, label: string, price: string | null | undefined, tone: AxisLevel['tone'], hint: string | null, why: string | null = null) => {
    if (price !== null && price !== undefined && Number.isFinite(Number(price))) raw.push({ key, label, price, tone, hint });
    else if (why) gaps.push({ label, why });
  };
  const tp = h.tp_lines;
  if (tp && (tp.tp1 !== null || tp.tp2 !== null)) {
    put('tp1', '익절 1', tp.tp1, 'tp', tp.tp1_basis ? say('tpBasis', tp.tp1_basis, tp.tp1_basis) : null);
    put('tp2', '익절 2', tp.tp2, 'tp', tp.tp2 !== null ? `${tp.tp2_basis ? `${say('tpBasis', tp.tp2_basis, tp.tp2_basis)} · ` : ''}그림만 — 닿아도 팔지 않음` : null);
  } else if (lv?.target) {
    put('target', '목표', lv.target, 'tp', '셋업 목표가(시나리오 보드)');
  } else {
    gaps.push({ label: '익절', why: headClause(h.tp_lines_blank_reason ?? lv?.why.target ?? (lot ? '익절선 · 목표 없음' : (l.lotWhy ?? NO_REASON))).head });
  }
  const mark = h.valuation?.mark ?? null;
  put('now', '현재가', mark?.price ?? null, 'now', l.mark.tip, l.mark.tip ? headClause(l.mark.tip).head : '러너 기준가 없음');
  const avg = l.held ? (l.source === 'broker' && l.broker?.avg_price ? l.broker.avg_price : h.avg_price) : h.avg_price;
  put('avg', l.held ? '평단' : '진입 지정가', avg, 'avg', l.held ? (l.source === 'broker' ? '증권사 잔고 평단' : '러너 장부 평단') : '체결 전 — 걸어 둔 진입 지정가');
  if (lot === null) gaps.push({ label: '진입 · 사다리 다리', why: headClause(l.lotWhy ?? NO_REASON).head });
  put('e', '진입', lv?.e ?? null, 'e', '셋업 진입가', lot ? (lv?.why.e ?? null) : null);
  const legs = lot?.legs ?? [];
  const kinds = new Map<string, number>();
  for (const x of legs) kinds.set(x.kind, (kinds.get(x.kind) ?? 0) + 1);
  const seen = new Map<string, number>();
  for (const x of legs) {
    const n = (seen.get(x.kind) ?? 0) + 1;
    seen.set(x.kind, n);
    const name = say('judgeRungKind', x.kind, x.kind);
    const words = legWords(x);
    const label = `${(kinds.get(x.kind) ?? 0) > 1 ? `${name} ${n}` : name} ${priceText(x.qty)}주 · ${words.short}`;
    put(`leg${x.kind}${n}`, label, x.price, legAhead(x) ? 'leg' : 'legoff', words.tip);
  }
  const xc = h.thesis?.memory?.x_confirm ?? null;
  const xLine = h.x ?? lv?.x ?? null;
  const atr = h.thesis?.memory?.atr_at_entry ?? null;
  const xBasis = lv?.x_scenario
    ? `시나리오 X ${priceText(lv.x_scenario)} → 첫 체결 평단 − 진입 일봉 ATR${atr ? ` ${priceText(atr)}` : ''}(호가 내림)로 옮긴 선 = min(시나리오 X, 평단 − 1 ATR) · 시나리오 X 는 진입 여유(X − 손절)에만 씀`
    : lot
      ? (lv?.why.x_scenario ?? null)
      : null;
  const under = xc?.price && xLine && !xc.broken && Number(xc.price) < Number(xLine) ? ' — X 아래지만 이탈 여유(버퍼) 안' : '';
  const xJudged = xc?.date
    ? `${xc.date} 종가 판정${xc.price ? ` 판정가 ${priceText(xc.price)}` : ''}${xc.actual_close ? ` · 실제 종가 ${priceText(xc.actual_close)}` : ''} · ${xc.broken ? '이탈' : '유지'}${under}`
    : null;
  const xHint = ['러너가 종가로 판정하는 무효선 — 장중 이탈은 봐줌', xBasis, xJudged].filter(Boolean).join('\n');
  // O-27: 미장 새 판 로트는 무효선(종가 이탈 청산)이 없음 — 축에 무효선을 그리지 않고 사유만(손절선만).
  if (h.x_close_break === false) gaps.push({ label: '무효선', why: h.x_close_break_note ?? NO_X_CLOSE });
  else put('x', '무효선', xLine, 'x', xHint, h.x_blank_reason ?? lv?.why.x ?? null);
  const raised = h.initial_stop && h.stop && h.initial_stop !== h.stop ? `최초 ${priceText(h.initial_stop)} → 지금 ${priceText(h.stop)}` : null;
  put('h', '손절선', h.stop ?? lv?.h ?? null, 'h', ['장중 닿으면 바로 청산', raised].filter(Boolean).join(' · '), h.stop === null ? (lv?.why.h ?? '러너 로트에 걸린 손절 없음') : null);
  return { levels: placeLevels(raw), gaps };
}

/** 축 칸 자리 — 같은 가격은 한 칸(이름을 합침 — 앞 칸의 색), 높은 가격부터, 위치 = 최소 · 최대 가격 사이 비율(후보 축도 같은 규칙). */
export function placeLevels(raw: readonly Omit<AxisLevel, 'pos'>[]): AxisLevel[] {
  const byPrice = new Map<string, Omit<AxisLevel, 'pos'>>();
  for (const r of raw) {
    const k = String(Number(r.price));
    const had = byPrice.get(k);
    if (had) byPrice.set(k, { ...had, label: `${had.label} · ${r.label}`, hint: [had.hint, r.hint].filter(Boolean).join('\n') || null });
    else byPrice.set(k, r);
  }
  const merged = [...byPrice.values()].sort((a, b) => Number(b.price) - Number(a.price) || TONE_ORDER[a.tone] - TONE_ORDER[b.tone]);
  const nums = merged.map((r) => Number(r.price));
  const lo = Math.min(...nums);
  const hi = Math.max(...nums);
  return merged.map((r) => ({ ...r, pos: hi === lo ? 0.5 : (Number(r.price) - lo) / (hi - lo) }));
}

/** 축 글자 자리 — 칸 위치(0–1)를 높이 `height` 의 y 로 옮기고, 글자가 `gap` 보다 가까우면 아래로 밀었다가 축 밖이면 위로 되민다. */
export function labelSlots(pos: readonly number[], height: number, gap: number): number[] {
  const y = pos.map((p) => (1 - p) * height);
  for (let i = 1; i < y.length; i++) y[i] = Math.max(y[i], y[i - 1] + gap);
  if (y.length && y[y.length - 1] > height) {
    y[y.length - 1] = height;
    for (let i = y.length - 2; i >= 0; i--) y[i] = Math.min(y[i], y[i + 1] - gap);
  }
  return y.map((v) => Math.max(0, v));
}

const negText = (v: string) => (v.startsWith('-') ? priceText(v) : `−${priceText(v)}`);

/**
 * 위험 — 손절 시 손실 · 동결 1R · 걸린 주문 포함(서버 위험 예산의 로트 몫 `risk_budget.by_position`) · R 배수(보드) · 비중 · 베타 · 오늘 ·
 * 지수 대비 · 섹터 대비(포트 위험). 빈 칸은 서버 사유 머리말을 값 자리에.
 */
export function riskFacts(l: HoldingLine, pos: RiskBudgetPosition | null, posWhy: string | null): Fact[] {
  const out: Fact[] = [];
  const why = (w: string | null | undefined): { why: string; hint: string | null } => {
    const h = headClause(w ?? NO_REASON);
    return { why: h.head, hint: h.tip };
  };
  const posBlank = pos === null ? (posWhy ?? '위험 예산에 이 로트 없음') : pos.blank_reason;
  const money = (label: string, v: string | null, hint: string, neg = false) => {
    if (v !== null) out.push({ label, value: neg ? negText(v) : priceText(v), tone: neg ? 'down' : null, hint });
    else out.push({ label, value: null, ...why(posBlank) });
  };
  if (l.held) {
    money('손절 시 손실', pos?.at_stop_risk ?? null, '지금 걸린 손절선에서 다 나가면', true);
    money('진입 위험', pos?.frozen_1r ?? null, '진입 때 정해 둔 한 번의 위험 금액(1R)');
    money('걸린 주문 포함 위험', pos?.committed_risk ?? null, '체결분 + 걸린 분할매수 · 진입 주문까지');
    const r = l.lot ? rText(l.lot.r_multiple_bp) : null;
    out.push(r !== null ? { label: 'R 배수', value: r, tone: (l.lot?.r_multiple_bp ?? 0) > 0 ? 'up' : (l.lot?.r_multiple_bp ?? 0) < 0 ? 'down' : null, hint: '러너 표시 평가 ÷ 진입 위험(1R)' } : { label: 'R 배수', value: null, ...why(l.lot ? '러너 표시 평가가 R 배수를 싣지 않음' : l.lotWhy) });
    out.push(l.toStop.text ? { label: '손절까지', value: l.toStop.text, hint: l.toStop.tip } : { label: '손절까지', value: null, ...why(l.toStop.tip) });
  }
  const cell = (label: string, c: Cell, dir: Dir = null) => {
    if (c.text) out.push({ label, value: c.text, tone: dir === 'up' || dir === 'down' ? dir : null, hint: c.tip });
    else if (c.tip) out.push({ label, value: null, ...why(c.tip) });
  };
  cell('비중', l.weight);
  cell('베타', l.beta);
  cell('오늘', l.today, l.today.dir);
  cell('지수 대비', l.vsIndex, l.vsIndex.dir);
  cell('섹터 대비', l.vsSector, l.vsSector.dir);
  return out;
}

/**
 * 같은 사유가 여러 줄 값 자리에 되풀이되면(포트 위험 응답에 종목 없음 → 비중 · 베타 · 오늘 · 지수 대비 …) 그 줄들은 "—"(사유는 툴팁)로,
 * 사유는 아래 한 줄로 한 번만: "비중 · 베타 · 오늘 — 사유". `shown` = 이 화면에 이미 글자로 나온 사유(축 아래 빈 칸 줄 등) — 그 사유를
 * 다시 값 자리에 쓰지 않는다(줄은 "—"). 한 번만 나오는 사유는 그대로 값 자리에(2026-11-02 화면 점검).
 */
export function foldRepeatedWhy(facts: readonly Fact[], shown: ReadonlySet<string> = new Set()): { facts: Fact[]; notes: string[]; whys: string[] } {
  const count = new Map<string, number>();
  for (const f of facts) if (f.value === null && f.why) count.set(f.why, (count.get(f.why) ?? 0) + 1);
  const labels = new Map<string, string[]>();
  const out = facts.map((f) => {
    if (f.value !== null || !f.why) return f;
    const many = (count.get(f.why) ?? 0) > 1;
    if (!many && !shown.has(f.why)) return f;
    if (many && !shown.has(f.why)) labels.set(f.why, [...(labels.get(f.why) ?? []), f.label]);
    return { ...f, why: '—', hint: f.hint ?? f.why };
  });
  return { facts: out, notes: [...labels].map(([why, ls]) => `${ls.join(' · ')} — ${why}`), whys: [...labels.keys()] };
}

/** 보유 기록 — 상태 · 진입일 · 본 세션 · 보유 중 고점 · 손절 상향 · 다음 주문 · 섹터 · 슬리브 · 평단 · 손익 출처(러너 관리 기록 · 로트 행 그대로). */
export function recordFacts(l: HoldingLine): Fact[] {
  const out: Fact[] = [];
  const m = l.row.thesis?.memory ?? null;
  out.push({ label: '상태', value: l.status.text, hint: l.status.tip });
  if (!l.held && l.entryGap) {
    out.push(l.entryGap.text ? { label: '진입까지', value: l.entryGap.text, hint: l.entryGap.tip } : { label: '진입까지', value: null, why: headClause(l.entryGap.tip ?? NO_REASON).head, hint: l.entryGap.tip });
  }
  if (m) {
    if (m.entry_date) out.push({ label: '진입일', value: `${m.entry_date}${m.sessions_seen !== null ? ` · ${m.sessions_seen}세션째` : ''}` });
    if (m.high_water) out.push({ label: '보유 중 고점', value: priceText(m.high_water) });
  } else if (l.row.thesis?.blank_reason) {
    const h = headClause(l.row.thesis.blank_reason);
    out.push({ label: '관리 기록', value: null, why: h.head, hint: h.tip });
  }
  const raise = raiseCell(l.row);
  if (raise) out.push({ label: '손절 상향', value: raise.text, hint: raise.tip });
  out.push(l.next.lines.length ? { label: '다음 주문', value: l.next.lines.join(' · '), hint: l.next.tip } : { label: '다음 주문', value: null, why: headClause(l.next.tip ?? '남은 사다리 다리 · 익절선 없음').head, hint: l.next.tip });
  if (l.meta) out.push({ label: '섹터 · 슬리브', value: l.meta });
  out.push({ label: '평단 · 손익 출처', value: l.source === 'broker' ? '증권사 잔고' : '봇 장부', hint: l.source === 'broker' ? null : l.brokerWhy });
  return out;
}

export function holdingsHead(lines: readonly HoldingLine[]): string {
  const held = lines.filter((l) => l.held).length;
  const wait = lines.length - held;
  return `보유 ${held}${wait ? ` · 체결 전 ${wait}` : ''}`;
}
