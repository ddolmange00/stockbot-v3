/**
 * 자동매매 › 포트폴리오의 보유 · 주문 한 표(정민님 10-22 — "보유 · 주문 표가 셋으로 나뉘어 같은 종목을 되풀이", 계좌마다 표 하나).
 * 원천 셋을 로트(`position_id`) 한 줄로 잇는다 — 값은 서버 것 그대로, 여기서는 줄을 잇고 칸 글자를 고를 뿐이다:
 * - `ui.runtime_portfolio.v1` holdings — 로트 · 수량 · 평단(체결 전이면 진입 지정가) · 러너 기준가 · 평가손익 · 수익률(원가 = 평단 × 수량 대비,
 *   진입 수수료와 가정 청산 수수료를 뺀 값) ·
 *   손절 · 무효선 · 손절 상향 · 익절선.
 * - `ui.portfolio_risk.v1` holdings — 종목(`instrument_id`)의 평가 비중(평가액 ÷ 평가된 보유 합) · 오늘 % · 지수 대비 · 섹터 대비 · 베타 ·
 *   오늘 손익(기여). 한 종목에
 *   로트가 여럿이면 첫 보유 로트 줄에만(같은 사실을 두 번 보이지 않는다).
 * - `ui.scenario_board.v1?rows=LOT` — 로트의 다음 주문(계획 · 걸린 사다리 다리 · 불타기 · 본진입)과 체결 전 로트의 진입 지정가까지 거리(서버 bp).
 * - 증권사 잔고 행(`holdings[].broker`, 정민님 10-22 — "주문 들어간 평단이라던가 실제 손익 그런 거 그냥 호출해서") — 그 종목을 든 로트가
 *   하나면 수량 · 평단 · 평가금 · 평가손익 · 수익률을 증권사 값으로 보인다(러너 값은 툴팁). 로트가 여럿이면(증권사는 종목당 한 행) 러너 값 + 툴팁에 증권사 합.
 * 체결 전 로트(서버 `held = false`)는 손익 칸을 비운다 — 수량 0 인 로트에 평가가 실려 와도 보이지 않는다(그 값은 보유가 아니다).
 * 정렬: 보유(평가 비중 큰 순 · 비중 없으면 뒤, 같으면 서버 순서) → 체결 전 로트(서버 순서).
 */
import { NO_REASON, headClause } from '../../blank';
import type { BrokerHolding, HoldingRow } from '../../data/runtime';
import type { PortfolioRiskData, RiskHolding } from '../../data/portfolioRisk';
import type { BoardLot, ScenarioBoardData } from '../../data/scenarioBoard';
import { bpText } from '../../data/valuation';
import { kstStamp, signed } from '../../format';
import { say } from '../../glossary';
import type { Fact } from '../../widgets/FactList.svelte';
import { priceText } from '../analysis/view';
import { shareText } from './ledger';
import { decimalDirection, extendedSession, markCell, notHeld, notHeldNote, raiseCell, tpCell } from './view';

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
  /** 다음 주문 — 계획 · 걸린 다리 한 줄씩. */
  next: { lines: string[]; tip: string | null };
  weight: Cell;
  weightBp: number | null;
}

const EMPTY: Cell = { text: '', tip: null };
const EMPTY_DIR: DirCell = { text: '', tip: null, dir: null };

/** 남은 다리 — 계획만(주문 전) · 주문 걸림. 체결 · 취소 · 폐기는 다음 주문이 아니다. */
const LIVE_LEG = new Set(['PLANNED', 'WORKING']);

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
    h.x !== null ? `무효선 X ${priceText(h.x)}(종가 판정)` : h.x_blank_reason ? `무효선 X — ${h.x_blank_reason}` : null,
    raise ? `${raise.text}${raise.tip ? ` — ${raise.tip}` : ''}` : null,
  ]
    .filter(Boolean)
    .join('\n');
  if (h.stop === null) return { text: '', tip: tip || '러너 로트에 걸린 손절 없음' };
  return { text: priceText(h.stop), tip: tip || null };
}

function nextOf(h: HoldingRow, lot: BoardLot | null, boardWhy: string | null): HoldingLine['next'] {
  const tp = tpCell(h);
  const legs = (lot?.legs ?? []).filter((l) => LIVE_LEG.has(l.status));
  const lines = legs.map((l) => `${say('judgeRungKind', l.kind, l.kind)} ${priceText(l.price)} × ${priceText(l.qty)}${l.status === 'WORKING' ? ' · 걸림' : ''}`);
  if (tp && tp.text) lines.push(tp.text);
  const tip = [
    ...legs.map((l) => `${say('judgeRungKind', l.kind, l.kind)} ${priceText(l.price)} · ${priceText(l.qty)}주 · ${say('rungStatus', l.status, l.status)}`),
    tp?.tip || null,
    lot === null ? `사다리 다리 — ${boardWhy ?? '시나리오 보드에 이 로트 없음'}` : null,
  ].filter((x): x is string => !!x);
  if (lines.length === 0) {
    const why = lot === null ? (boardWhy ?? '시나리오 보드에 이 로트 없음') : '남은 사다리 다리 · 익절선 없음';
    return { lines: [], tip: [why, h.tp_lines_blank_reason].filter(Boolean).join(' · ') || null };
  }
  return { lines, tip: tip.join('\n') || null };
}

function riskCells(r: RiskHolding | null, whyNone: string, d: PortfolioRiskData | null): Pick<HoldingLine, 'today' | 'vsIndex' | 'vsSector' | 'beta' | 'weight' | 'weightBp'> {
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
  return {
    today: {
      text: r.today_pct !== null ? `${signed(r.today_pct)}%` : '',
      dir: numDir(r.today_pct),
      tip: [
        r.today_pct === null ? (r.today_pct_blank_reason ?? NO_REASON) : `러너 기준가 ÷ 기준 세션 종가${r.base_close !== null ? ` ${priceText(String(r.base_close))}` : ''} − 1`,
      ]
        .filter(Boolean)
        .join('\n'),
      sub: null,
    },
    vsIndex: {
      text: r.vs_index_pp !== null ? pp(r.vs_index_pp) : '',
      dir: numDir(r.vs_index_pp),
      tip: r.vs_index_pp === null ? (r.vs_index_pp_blank_reason ?? NO_REASON) : `${bench} 오늘 ${benchToday !== null ? `${signed(benchToday)}%` : '—'}`,
    },
    vsSector: {
      text: r.vs_sector_pp !== null ? pp(r.vs_sector_pp) : '',
      dir: numDir(r.vs_sector_pp),
      tip: r.vs_sector_pp === null ? (r.vs_sector_pp_blank_reason ?? NO_REASON) : `${r.sector_name} 오늘 ${r.sector_today_pct !== null ? `${signed(r.sector_today_pct)}%` : '—'}${r.sector_at ? ` · ${kstStamp(r.sector_at)} 수신` : ''}`,
    },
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
      ? `증권사 잔고는 종목 합 — ${h.broker.lots_of_symbol}로트 · ${h.broker.qty ?? '—'}주 · 평단 ${priceText(h.broker.avg_price)} · 손익 ${h.broker.pnl ? plus(h.broker.pnl) : '—'}`
      : held && h.broker && external !== null
        ? `증권사 보유 ${h.broker.qty ?? '—'}주 중 ${external}주는 직접 보유분(자동매매 밖) — 로트는 자기 ${priceText(h.qty)}주만 관리 · 증권사 평단 ${priceText(h.broker.avg_price)} · 손익 ${h.broker.pnl ? plus(h.broker.pnl) : '—'}은 합산 값`
        : null;
    let bc: { pnl: DirCell; pnlPct: DirCell } | null = null;
    if (b) {
      const pnlB: DirCell = b.pnl !== null
        ? { text: plus(b.pnl), dir: decimalDirection(b.pnl), tip: [brokerAge, qtyNote, runnerNote].filter(Boolean).join('\n') }
        : { ...EMPTY_DIR, tip: `${brokerAge}에 평가손익 없음${runnerNote ? `\n${runnerNote}` : ''}` };
      const pctB: DirCell = b.pnl_rate_pct !== null
        ? { text: `${decimalDirection(b.pnl_rate_pct) === 'up' ? '+' : ''}${priceText(b.pnl_rate_pct)}%`, dir: decimalDirection(b.pnl_rate_pct), tip: `${brokerAge} 수익률(매입금액 대비)` }
        : { ...EMPTY_DIR, tip: `${brokerAge}에 수익률 없음` };
      bc = { pnl: pnlB, pnlPct: pctB };
    }
    const pnl: DirCell = !held
      ? EMPTY_DIR
      : v?.unrealized_net
        ? {
            text: plus(v.unrealized_net),
            dir: decimalDirection(v.unrealized_net),
            tip: [`평가손익 ${v.unrealized_net}(서버 값 — 진입 수수료와 가정 청산 수수료를 뺌)`, v.unrealized_gross ? `수수료 전 ${plus(v.unrealized_gross)}` : null, v.close_fee ? `가정 청산 수수료 ${priceText(v.close_fee)}` : null].filter(Boolean).join(' · '),
          }
        : { ...EMPTY_DIR, tip: v?.blank_reason ?? '러너가 이 로트의 평가를 게시하지 않음' };
    const pnlPct: DirCell = !held
      ? EMPTY_DIR
      : v && v.unrealized_net_bp_of_cost !== null
        ? { text: bpText(v.unrealized_net_bp_of_cost) ?? '', dir: numDir(v.unrealized_net_bp_of_cost), tip: `원가(평단 × 수량) 대비 · 진입 수수료와 가정 청산 수수료를 뺀 손익${v.r_multiple_bp !== null ? ` · R ${signed(v.r_multiple_bp / 100)}` : ''}` }
        : { ...EMPTY_DIR, tip: v?.blank_reason ?? v?.r_blank_reason ?? '러너가 이 로트의 평가를 게시하지 않음' };
    const evalAmt: Cell = !held
      ? EMPTY
      : b && b.eval_amount !== null
        ? { text: priceText(b.eval_amount), tip: `${brokerAge} 평가금액${b.purchase_amount !== null ? ` · 매입금액 ${priceText(b.purchase_amount)}` : ''}` }
        : v?.market_value
          ? { text: priceText(v.market_value), tip: `러너 평가액${manyNote ? `\n${manyNote}` : ''}` }
          : { text: '', tip: v?.blank_reason ?? '러너가 이 로트의 평가를 게시하지 않음' };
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
        pnl: bc ? bc.pnl : manyNote ? { ...pnl, tip: [pnl.tip, manyNote].filter(Boolean).join('\n') } : pnl,
        pnlPct: bc ? bc.pnlPct : pnlPct,
        evalAmt,
        source: b ? 'broker' : 'runner',
        broker: held ? h.broker : null,
        brokerWhy: held ? (h.broker ? null : h.broker_blank_reason) : null,
        entryGap,
        ...riskCells(rr, riskWhy, risk),
        stop: stopOf(h),
        next: nextOf(h, lot, boardWhy),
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
 * 진입까지 거리. 표의 나머지 칸은 `holdingFacts`(시트).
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

/**
 * 폰 보유 시트의 이름–값 줄 — 데스크 표의 칸 전부(상태 · 수량 · 평단/지정가 · 현재가 · 평가금액 · 평가손익 · 수익률 · 진입까지 · 오늘 · 지수 대비 ·
 * 섹터 대비 · 베타 · 손절 · 다음 주문 · 비중) + 섹터 · 슬리브 · 값의 출처. 빈 칸은 그 칸 툴팁(서버 사유)이 있을 때만 사유를 값 자리에.
 */
export function holdingFacts(l: HoldingLine): Fact[] {
  const out: Fact[] = [];
  const tone = (d: Dir) => (d === 'up' || d === 'down' ? d : null);
  const add = (label: string, c: Cell | null, dir: Dir = null, extra: string | null = null) => {
    if (!c) return;
    const text = [c.text, extra].filter(Boolean).join(' · ');
    if (text) out.push({ label, value: text, hint: c.tip, tone: tone(dir) });
    else if (c.tip) {
      // 사유 문장은 머리말만 값 자리에, 문장 전체는 툴팁(원천 이름이 섞인 긴 문장을 시트에 펼치지 않는다).
      const h = headClause(c.tip);
      out.push({ label, value: null, why: h.head, hint: h.tip });
    }
  };
  add('상태', l.status);
  add('수량', l.qty.text ? { ...l.qty, text: `${l.qty.text}주` } : l.qty);
  add(l.price.limit ? '진입 지정가' : '평단', l.price);
  add('현재가', l.mark, null, l.mark.age);
  if (l.held) {
    add('평가금액', l.evalAmt);
    add('평가손익', l.pnl, l.pnl.dir);
    add('수익률', l.pnlPct, l.pnlPct.dir);
  } else {
    add('진입까지', l.entryGap);
  }
  add('오늘', l.today, l.today.dir, l.today.sub);
  add('지수 대비', l.vsIndex, l.vsIndex.dir);
  add('섹터 대비', l.vsSector, l.vsSector.dir);
  add('베타', l.beta);
  add('손절', l.stop);
  add('다음 주문', { text: l.next.lines.join(' · '), tip: l.next.tip });
  add('비중', l.weight);
  if (l.meta) out.push({ label: '섹터 · 슬리브', value: l.meta });
  out.push({ label: '평단 · 손익 출처', value: l.source === 'broker' ? '증권사 잔고' : '봇 장부', hint: l.source === 'broker' ? null : l.brokerWhy });
  return out;
}

export function holdingsHead(lines: readonly HoldingLine[]): string {
  const held = lines.filter((l) => l.held).length;
  const wait = lines.length - held;
  return `보유 ${held}${wait ? ` · 체결 전 ${wait}` : ''}`;
}
