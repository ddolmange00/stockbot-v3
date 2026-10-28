import { describe, expect, it } from 'vitest';
import { bookCounts, liveBookPath, parseLiveBookModel } from './liveBook';
import { purposeOf } from './orderBook';

// 서버 `runtime/live_book.rs` live_book_for 의 모양 — 칸의 빈 사유는 {code,text} 객체로 오고 가드가 문장으로 바꾼다.
const na = (text: string) => ({ code: 'NOT_APPLICABLE', text });
const gone = (text: string) => ({ code: 'UNJUDGEABLE', text, input: '토스 계좌 스냅샷', quality: '읽지 못함' });

const lotValuation = {
  market_value: '720000',
  unrealized_gross: '20000',
  close_fee: '1500',
  unrealized_net: '17000',
  unrealized_net_bp_of_cost: 242,
  r_multiple_bp: null,
  close_fee_basis: 'toss-kr-2026',
  mark: null,
  r_blank_reason: '이 로트에는 1R 이 없음',
  blank_reason: null,
};

const lot = (book: string | null, intervention: string | null) => ({
  position_id: 'KR-LIVE-1:lot:1',
  qty: '10',
  avg_price: '70000',
  strategy: book === 'MANUAL_LIVE' ? 'HUMAN_MANUAL' : 'S04',
  package_version: '1',
  scenario_id: 'sc-1',
  opened_at: '2026-10-15T00:10:00Z',
  updated_at: '2026-10-15T00:10:00Z',
  economic_book: book,
  ...(book === null ? { economic_book_blank_reason: gone('로트 원장을 다시 세우지 못한 종목 KRX:000660') } : {}),
  intervention,
  ...(intervention === null ? { intervention_blank_reason: gone('로트 원장을 다시 세우지 못한 종목 KRX:000660') } : {}),
  realized_pnl: '0',
  accrued_fee: '105',
  valuation: lotValuation,
});

const tossHolding = (qty: string) => ({
  position_id: 'p1',
  symbol: '005930',
  name: '삼성전자',
  market: 'KR',
  currency: 'KRW',
  quantity: qty,
  avg_price: '70000',
  last_price: '72000',
  price_as_of: '2026-10-15T01:00:00Z',
  purchase_amount: '700000',
  market_value: '720000',
  market_value_after_cost: '718000',
  pnl: '20000',
  pnl_after_cost: '18000',
  pnl_rate: '0.0285',
  pnl_rate_after_cost: '0.0257',
  daily_pnl: '1000',
  daily_rate: '0.0014',
  commission: '105',
  tax: null,
  tax_blank_reason: { code: 'UNJUDGEABLE', text: '토스 보유 응답의 비용(cost)에 tax 칸이 없음', input: '토스 보유 응답 cost', quality: '칸 없음' },
  ownership: 'MANUAL_EXTERNAL',
  execution_authority: 'ADVISORY_ONLY',
});

const order = (agreement: string, extra: Record<string, unknown> = {}) => ({
  order_id: `o-${agreement}`,
  broker_order_id: 'toss:A1',
  intent_id: 'i-1',
  instrument_id: 'KRX:005930',
  symbol: '005930',
  name: '삼성전자',
  side: 'BUY',
  order_kind: 'LIMIT',
  qty: '10',
  filled_qty: '10',
  limit_price: '70000',
  state: 'FILLED',
  working: false,
  submitted_at: '2026-10-15T00:09:00Z',
  updated_at: '2026-10-15T00:10:00Z',
  booked_fee: '105',
  broker: { status: 'FILLED', quantity: '10', filled_quantity: '10', average_filled_price: '70000', commission: '105', tax: '0', at: '2026-10-15T00:10:00Z' },
  agreement,
  agreement_reason: null,
  fee_differs: false,
  ...extra,
});

function envelope(data: Record<string, unknown>) {
  return {
    schema: 'ui.runtime_live_book.v1',
    snapshot_id: '0123456789abcdef',
    generated_at: '2026-10-15T01:00:05Z',
    source: { kind: 'RUNTIME', files: [] },
    data: {
      account_id: 'KR-LIVE-1',
      market: 'KR',
      currency: 'KRW',
      venue: 'TOSS',
      fee_schedule: 'toss-kr-2026',
      account_check: { state: 'MATCH', blank_reason: null },
      broker: { observed_at: '2026-10-15T01:00:00Z', status: 'LIVE', account_ref: 'toss_acct_…1234', orders_read_at: '2026-10-15T01:00:01Z', blank_reason: null },
      holdings: [
        {
          symbol: '005930',
          instrument_id: 'KRX:005930',
          name: '삼성전자',
          book_qty: '10',
          lots: [lot('AUTO_LIVE', 'HUMAN_INTERVENED')],
          broker: tossHolding('12'),
          agreement: 'QTY_DIFFERS',
          agreement_reason: null,
          reconcile: [
            {
              reconcile_id: 'r1',
              instrument_id: 'KRX:005930',
              symbol: '005930',
              name: '삼성전자',
              order_id: null,
              order_id_blank_reason: na('계좌·종목 단위 대조'),
              state: 'DIVERGED_KNOWN',
              expected: { qty: '10' },
              observed: { qty: '12' },
              detail: 'broker holds 12, the book 10',
              opened_at: '2026-10-15T00:59:00Z',
            },
          ],
          backup_stop: { state: 'WATCHING', conditional_id: 'c-1', qty: '10', trigger: '65800', expire_date: '2026-11-13', sent_at: '2026-10-15T00:11:00Z', updated_at: '2026-10-15T00:11:01Z' },
          backup_outcomes: [{ outcome: 'MOVED', symbol: '005930', from: '65000', to: '65800' }],
        },
        {
          symbol: '000660',
          instrument_id: 'KRX:000660',
          name: 'SK하이닉스',
          book_qty: null,
          book_qty_blank_reason: na('러너 장부에 이 종목의 열린 로트 없음'),
          lots: [],
          broker: tossHolding('3'),
          agreement: 'BROKER_ONLY',
          agreement_reason: null,
          reconcile: [],
          backup_stop: null,
          backup_stop_blank_reason: na('러너 로트가 없는 종목 — 예비 손절을 걸지 않음'),
          backup_outcomes: [],
        },
        {
          symbol: '035420',
          instrument_id: 'KRX:035420',
          name: 'NAVER',
          book_qty: '5',
          lots: [lot(null, null)],
          broker: null,
          broker_blank_reason: na('토스 보유에 이 종목 없음'),
          agreement: 'NOT_COMPARED',
          agreement_reason: '토스 관측 뒤에 이 종목의 로트 · 체결이 바뀜 — 다음 관측에서 비교',
          reconcile: [],
          backup_stop: null,
          backup_stop_blank_reason: na('이 종목의 예비 손절 행 없음'),
          backup_outcomes: null,
          backup_outcomes_blank_reason: gone('실거래 집행 상태 파일 없음'),
        },
      ],
      orders: [
        order('MATCH'),
        order('FILLED_DIFFERS', { order_id: 'o-2', state: 'PARTIAL', working: true, filled_qty: '3', fee_differs: null, fee_differs_blank_reason: na('비교하지 않음') }),
        order('NO_BROKER_ID', {
          order_id: 'o-3',
          broker_order_id: null,
          broker_order_id_blank_reason: na('토스가 아직 주문 번호를 주지 않음'),
          state: 'SUBMITTED',
          working: true,
          filled_qty: '0',
          booked_fee: null,
          booked_fee_blank_reason: na('체결 전'),
          broker: null,
          broker_blank_reason: na('토스 주문 번호 전'),
          agreement_reason: '토스가 아직 주문 번호를 주지 않음',
          fee_differs: null,
          fee_differs_blank_reason: na('비교하지 않음'),
        }),
        order('MATCH', { order_id: 'o-4', fee_differs: true, broker: { status: 'FILLED', quantity: '10', filled_quantity: '10', average_filled_price: '70000', commission: '110', tax: '0', at: null, at_blank_reason: na('시각 없음') } }),
      ],
      orders_ended_truncated: false,
      fills: [
        {
          fill_id: 'toss:A1:10',
          order_id: 'o-MATCH',
          instrument_id: 'KRX:005930',
          symbol: '005930',
          name: '삼성전자',
          side: 'BUY',
          qty: '10',
          price: '70000',
          fee: '105',
          attribution: 'ORDER_ID',
          occurred_at: '2026-10-15T00:10:00Z',
          blank_reason: null,
        },
      ],
      fills_truncated: false,
      reconcile: [],
      broker_only_orders: [
        { order_id: 'B9', symbol: '000660', name: 'SK하이닉스', side: 'BUY', status: 'FILLED', quantity: '3', filled_quantity: '3', average_filled_price: '180000', commission: '81', tax: '0', at: '2026-10-14T05:00:00Z' },
      ],
      pnl: {
        basis: '러너 장부 — 실현 손익은 로트 원장이 수수료 · 세금을 뺀 값',
        account: {
          account_id: 'KR-LIVE-1',
          currency: 'KRW',
          scale: 0,
          opening: '10000000',
          cash: '9299895',
          reserved: '0',
          deployed: '700000',
          open_fee_basis: '105',
          accrued_fee: '105',
          realized_pnl: '0',
          revision: 7,
        },
        valuation: {
          nav_mark: '10017895',
          nav_after_close_fees: '10016395',
          market_value: '720000',
          unrealized_gross: '20000',
          unrealized_after_close_fees: '17000',
          close_fees: '1500',
          unrealized_after_close_fees_bp_of_book: 17,
          book_at_cost: '10000000',
          holdings_basis: 'BROKER_HOLDINGS_AT_MARK',
          holdings_as_of: '2026-10-15T01:00:00Z',
          holdings: 1,
          holdings_marked_live: 1,
          holdings_marked_stale: 0,
          published_at: '2026-10-15T01:00:00Z',
          status: 'LIVE',
          blank_reason: null,
        },
        broker_realized: null,
        broker_realized_blank_reason: na('토스의 실현 손익(선입선출)은 토스 계좌 전체의 것 — 계좌 페이지에'),
      },
      defects: [],
      gaps: [{ field: 'book_actor_per_action', reason: '행위 하나하나의 행위자는 로트 이력에' }],
      ...data,
    },
  };
}

describe('실거래 장부(ui.runtime_live_book.v1)', () => {
  it('러너 장부 · 실거래 집행 · 토스를 나란히 옮기고, 맞춤은 서버 값 그대로', () => {
    const got = parseLiveBookModel(envelope({})).data;
    const [samsung, hynix, naver] = got.holdings;
    expect(samsung.agreement).toBe('QTY_DIFFERS');
    expect(samsung.book_qty).toBe('10');
    expect(samsung.broker?.quantity).toBe('12');
    expect(samsung.lots[0].economic_book).toBe('AUTO_LIVE');
    expect(samsung.lots[0].intervention).toBe('HUMAN_INTERVENED');
    expect(samsung.reconcile[0].state).toBe('DIVERGED_KNOWN');
    expect(samsung.backup_stop?.trigger).toBe('65800');
    expect(samsung.backup_outcomes?.[0].outcome).toBe('MOVED');
    expect(samsung.broker?.reasons.tax).toContain('tax 칸이 없음');
    expect(hynix.reasons.book_qty).toContain('열린 로트 없음');
    // 원장을 다시 세우지 못한 로트: 장부는 null 과 그 까닭(추정하지 않음).
    expect(naver.lots[0].economic_book).toBeNull();
    expect(naver.lots[0].reasons.economic_book).toContain('다시 세우지 못한');
    expect(naver.backup_outcomes).toBeNull();
    expect(naver.reasons.backup_outcomes).toContain('상태 파일 없음');
    expect(got.orders?.[2].broker).toBeNull();
    expect(got.orders?.[2].reasons.broker).toContain('번호 전');
    expect(got.broker_only_orders?.[0].order_id).toBe('B9');
    expect(got.pnl.account?.realized_pnl).toBe('0');
    expect(got.pnl.valuation?.unrealized_after_close_fees).toBe('17000');
    expect(got.pnl.reasons.broker_realized).toContain('토스 계좌 전체');
  });

  it('맨 위 요약은 서버 행을 세기만 한다 — 토스에만 있는 종목 · 비교 안 한 종목은 따로', () => {
    const c = bookCounts(parseLiveBookModel(envelope({})).data);
    expect(c).toEqual({ held: 2, differs: 1, brokerOnly: 1, notCompared: 1, working: 2, orderDiffers: 1, feeDiffers: 1, reconcile: 0 });
  });

  it('집행 장부를 읽지 못하면 주문 · 체결 · 토스에만 있는 주문은 null 과 그 까닭', () => {
    const unread = gone('실거래 집행 장부 없음 — 이 배포에서 실거래 집행이 아직 기동하지 않음');
    const got = parseLiveBookModel(
      envelope({
        orders: null,
        orders_blank_reason: unread,
        fills: null,
        fills_blank_reason: unread,
        reconcile: null,
        reconcile_blank_reason: unread,
        broker_only_orders: null,
        broker_only_orders_blank_reason: unread,
      }),
    ).data;
    expect(got.orders).toBeNull();
    expect(got.reasons.orders).toContain('기동하지 않음');
    expect(bookCounts(got).working).toBe(0);
  });

  it('두 쪽의 토스 계좌가 다르면 그 판정과 까닭을 그대로 · 칸이 없는 옛 서버는 확인 전', () => {
    const got = parseLiveBookModel(
      envelope({ account_check: { state: 'ACCOUNT_MISMATCH', blank_reason: '서로 다른 토스 계좌를 읽음' } }),
    ).data;
    expect(got.account_check).toEqual({ state: 'ACCOUNT_MISMATCH', blank_reason: '서로 다른 토스 계좌를 읽음' });
    const old = envelope({});
    delete (old.data as Record<string, unknown>).account_check;
    expect(parseLiveBookModel(old).data.account_check.state).toBe('NOT_COMPARED');
  });

  it('모르는 맞춤 값은 거부하고, 주소는 계좌 하나', () => {
    const bad = envelope({});
    (bad.data.holdings as Record<string, unknown>[])[0].agreement = 'SORT_OF';
    expect(() => parseLiveBookModel(bad)).toThrow();
    expect(liveBookPath('KR-LIVE-1')).toBe('/api/v1/runtime/live-book?account=KR-LIVE-1');
  });

  it('주문의 계획 목적 · 편입 여부는 서버 칸 그대로 — 편입 매수는 신규 진입이 아니고, 못 읽었으면 빈칸(2026-10-27)', () => {
    const got = parseLiveBookModel(
      envelope({
        orders: [
          order('MATCH', { order_id: 'o-a', purpose: 'ADD', adopted: true }),
          order('MATCH', { order_id: 'o-e', purpose: 'ADD', adopted: false }),
          order('MATCH', {
            order_id: 'o-u',
            purpose: null,
            purpose_blank_reason: { code: 'UNJUDGEABLE', text: '주문의 집행 의도가 러너 기록에 없음 — 목적을 읽을 행이 없음' },
            adopted: null,
            adopted_blank_reason: { code: 'UNJUDGEABLE', text: '주문의 집행 의도가 러너 기록에 없음 — 목적을 읽을 행이 없음' },
          }),
          order('MATCH', { order_id: 'o-old' }),
        ],
      }),
    ).data;
    const by = new Map((got.orders ?? []).map((o) => [o.order_id, o]));
    const purpose = (id: string) => {
      const o = by.get(id)!;
      return purposeOf(o.intent_id, o.side, o.purpose, o.adopted);
    };
    expect(purpose('o-a')).toBe('ADOPTED_BUY');
    expect(purpose('o-e')).toBe('ENTRY');
    expect(purpose('o-u')).toBeNull();
    expect(by.get('o-u')!.reasons.purpose).toContain('러너 기록에 없음');
    // 옛 서버(칸 없음) — 신규 진입으로 짐작하지 않는다.
    expect(purpose('o-old')).toBeNull();
  });
});
