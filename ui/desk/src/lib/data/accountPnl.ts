/**
 * 계좌 손익 한 묶음(서버 `pnl` — `ui.runtime_account.v1` · `ui.runtime_auto.v1` · `ui.runtime_portfolio.v1`, 2026-10-28 정민님
 * "왤케 장부 맞는게없냐 도대체 한곳에서 불러서 계산하는게 아니야??" · "평단대비 손실이나 수익 얼만지만 중요하지").
 * 띠의 오늘 실현 · 누적 실현, 포트폴리오 위 평가손익 · 수익률 · 총평가금액, 보유 표의 평가손익 열, 체결 기록의 오늘 실현 합계, 손익 화면의
 * 첫 줄이 모두 이 값을 그대로 쓴다 — 화면은 금액을 더하거나 빼지 않는다. 칸 이름은 서버 `label`, 정의는 `yardstick`.
 * 값을 모르면 `amount: null` + `blank_reason`(0 이 아님). 옛 서버(묶음 없음) = null.
 */
import { fail, has, intOrNull, list, nullableObj, obj, opt, str, strOrNull, timeOrNull, type Obj } from './guard';
import { reasonSentence } from './reason';

const DECIMAL = /^-?\d+(?:\.\d+)?$/;

function decimalOrNull(value: unknown, path: string): string | null {
  if (value === null || value === undefined) return null;
  const s = str(value, path);
  if (!DECIMAL.test(s)) fail(path, '10진 문자열', value);
  return s;
}

/** 묶음의 한 값. */
export interface PnlFigure {
  label: string;
  amount: string | null;
  as_of: string | null;
  yardstick: string;
  source: string;
  blank_reason: string | null;
}

/** 보유 한 행(증권사 행 × 기준가) — `unrealized` = 보유수량 × 기준가 − 매입금액. */
export interface PnlHolding {
  instrument_id: string | null;
  symbol: string;
  qty: string;
  mark_price: string | null;
  mark_source: string | null;
  market_value: string | null;
  purchase: string | null;
  unrealized: string | null;
  unrealized_pct: string | null;
  close_fee: string | null;
  /** 평가손익이 빈 까닭. */
  blank_reason: string | null;
}

export interface AccountPnl {
  account_id: string;
  market: string;
  currency: string;
  read_at: string | null;
  /** 총손익(머리 값, 10-28 정민님) = 누적 실현 + 수수료 뺀 평가손익 — 기준가로 실시간. 그 전 서버 = null. */
  total_pnl: (PnlFigure & { pct: string | null; base: string | null }) | null;
  total_eval: PnlFigure & { broker_total: string | null; provisional: boolean; provisional_reason: string | null };
  since_opening: PnlFigure & { pct: string | null; base: string | null; base_label: string; base_at: string | null };
  unrealized: PnlFigure & { pct: string | null; purchase: string | null; market_value: string | null; rows: number | null };
  unrealized_after_fees: PnlFigure & { entry_fees: string | null; close_fees: string | null };
  realized_today: PnlFigure & { session: string | null; sells: number | null };
  realized_since_opening: PnlFigure & { sells: number | null };
  fees_today: PnlFigure & { ledger_amount: string | null; ledger_label: string | null };
  holdings: PnlHolding[];
  basis: { identity: string; gap: string | null; gap_close_fees: string | null; gap_rest: string | null; gap_text: string };
}

const dec = (o: Obj, key: string, path: string): string | null => decimalOrNull(opt(o, key) ?? null, `${path}.${key}`);

function figure(value: unknown, path: string): { o: Obj; f: PnlFigure } {
  const o = obj(value, path);
  return {
    o,
    f: {
      label: str(has(o, 'label', path), `${path}.label`),
      amount: decimalOrNull(has(o, 'amount', path), `${path}.amount`),
      as_of: timeOrNull(opt(o, 'as_of') ?? null, `${path}.as_of`),
      yardstick: str(has(o, 'yardstick', path), `${path}.yardstick`),
      source: str(has(o, 'source', path), `${path}.source`),
      blank_reason: strOrNull(opt(o, 'blank_reason') ?? null, `${path}.blank_reason`),
    },
  };
}

/** 입구가 문장으로 바꾸지 않는 사유 칸(`provisional_reason`) — 객체면 문장, 문장이면 그대로. */
function reasonOf(value: unknown, path: string): string | null {
  if (value === null || value === undefined) return null;
  if (typeof value === 'string') return value;
  return reasonSentence(obj(value, path), path);
}

/** 보유 한 행(묶음 `holdings[]`, 보유 표 로트의 `pnl_row`). */
export function parsePnlHolding(value: unknown, path: string): PnlHolding {
  const r = obj(value, path);
  const mark = opt(r, 'mark');
  const m = mark !== null && typeof mark === 'object' && !Array.isArray(mark) ? (mark as Obj) : null;
  return {
    instrument_id: strOrNull(opt(r, 'instrument_id') ?? null, `${path}.instrument_id`),
    symbol: str(has(r, 'symbol', path), `${path}.symbol`),
    qty: decimalOrNull(has(r, 'qty', path), `${path}.qty`) ?? '0',
    mark_price: m ? decimalOrNull(opt(m, 'price') ?? null, `${path}.mark.price`) : null,
    mark_source: m ? strOrNull(opt(m, 'source') ?? null, `${path}.mark.source`) : null,
    market_value: dec(r, 'market_value', path),
    purchase: dec(r, 'purchase', path),
    unrealized: dec(r, 'unrealized', path),
    unrealized_pct: dec(r, 'unrealized_pct', path),
    close_fee: dec(r, 'close_fee', path),
    blank_reason: strOrNull(opt(r, 'unrealized_blank_reason') ?? null, `${path}.unrealized_blank_reason`),
  };
}

export function parseAccountPnl(value: unknown, path: string): AccountPnl | null {
  return nullableObj(value ?? null, path, (o, p) => {
    const total = figure(has(o, 'total_eval', p), `${p}.total_eval`);
    const since = figure(has(o, 'since_opening', p), `${p}.since_opening`);
    const unreal = figure(has(o, 'unrealized', p), `${p}.unrealized`);
    const after = figure(has(o, 'unrealized_after_fees', p), `${p}.unrealized_after_fees`);
    const today = figure(has(o, 'realized_today', p), `${p}.realized_today`);
    const cum = figure(has(o, 'realized_since_opening', p), `${p}.realized_since_opening`);
    const fees = figure(has(o, 'fees_today', p), `${p}.fees_today`);
    const bp = `${p}.basis`;
    const basis = obj(has(o, 'basis', p), bp);
    const tp = opt(o, 'total_pnl');
    const head = tp === null || tp === undefined ? null : figure(tp, `${p}.total_pnl`);
    return {
      account_id: str(has(o, 'account_id', p), `${p}.account_id`),
      market: str(has(o, 'market', p), `${p}.market`),
      currency: str(has(o, 'currency', p), `${p}.currency`),
      read_at: timeOrNull(opt(o, 'read_at') ?? null, `${p}.read_at`),
      total_pnl: head ? { ...head.f, pct: dec(head.o, 'pct', `${p}.total_pnl`), base: dec(head.o, 'base', `${p}.total_pnl`) } : null,
      total_eval: {
        ...total.f,
        broker_total: dec(total.o, 'broker_total', `${p}.total_eval`),
        provisional: opt(total.o, 'provisional') === true,
        provisional_reason: reasonOf(opt(total.o, 'provisional_reason'), `${p}.total_eval.provisional_reason`),
      },
      since_opening: {
        ...since.f,
        pct: dec(since.o, 'pct', `${p}.since_opening`),
        base: dec(since.o, 'base', `${p}.since_opening`),
        base_label: strOrNull(opt(since.o, 'base_label') ?? null, `${p}.since_opening.base_label`) ?? '개설 기준',
        base_at: timeOrNull(opt(since.o, 'base_at') ?? null, `${p}.since_opening.base_at`),
      },
      unrealized: {
        ...unreal.f,
        pct: dec(unreal.o, 'pct', `${p}.unrealized`),
        purchase: dec(unreal.o, 'purchase', `${p}.unrealized`),
        market_value: dec(unreal.o, 'market_value', `${p}.unrealized`),
        rows: intOrNull(opt(unreal.o, 'rows') ?? null, `${p}.unrealized.rows`),
      },
      unrealized_after_fees: {
        ...after.f,
        entry_fees: dec(after.o, 'entry_fees', `${p}.unrealized_after_fees`),
        close_fees: dec(after.o, 'close_fees', `${p}.unrealized_after_fees`),
      },
      realized_today: {
        ...today.f,
        session: strOrNull(opt(today.o, 'session') ?? null, `${p}.realized_today.session`),
        sells: intOrNull(opt(today.o, 'sells') ?? null, `${p}.realized_today.sells`),
      },
      realized_since_opening: { ...cum.f, sells: intOrNull(opt(cum.o, 'sells') ?? null, `${p}.realized_since_opening.sells`) },
      fees_today: {
        ...fees.f,
        ledger_amount: dec(fees.o, 'ledger_amount', `${p}.fees_today`),
        ledger_label: strOrNull(opt(fees.o, 'ledger_label') ?? null, `${p}.fees_today.ledger_label`),
      },
      holdings: list(has(o, 'holdings', p), `${p}.holdings`, parsePnlHolding),
      basis: {
        identity: str(has(basis, 'identity', bp), `${bp}.identity`),
        gap: dec(basis, 'gap', bp),
        gap_close_fees: dec(basis, 'gap_close_fees', bp),
        gap_rest: dec(basis, 'gap_rest', bp),
        gap_text: str(has(basis, 'gap_text', bp), `${bp}.gap_text`),
      },
    };
  });
}

/** 보유 표 로트의 묶음 행(`pnl_row` — 같은 종목의 첫 보유 로트에만, 나머지 null + `pnl_row_blank_reason`). 옛 서버 = null. */
export function parsePnlRow(value: unknown, path: string): PnlHolding | null {
  if (value === null || value === undefined) return null;
  return parsePnlHolding(value, path);
}
