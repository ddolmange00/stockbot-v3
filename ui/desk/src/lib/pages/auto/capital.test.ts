/**
 * 자금 한 줄(정민님 2026-10-28 "지금 들어가있는 금액이 총 얼마이고 추매위해 남겨둔 금액은 얼마고 여유 금액은 얼마인지") — 서버 `capital` 을
 * 글자로만 바꾼다: 값은 서버 그대로, 빈 칸은 숫자 0 이 아니라 사유 머리말, 추매 부족은 0 보다 클 때만. 계좌 · 포트폴리오 두 모델 모두 같은 블록.
 */
import { describe, expect, it } from 'vitest';
import { fixtureRuntime, fixtureTopic } from '../../fixtures/index';
import { parseRuntimeAccount, parseRuntimeDetail, type RuntimePortfolioData } from '../../data/runtime';
import { capCarried, capCells } from './capital';
import type { AccountPnl } from '../../data/accountPnl';

/** 같은 응답의 계좌 손익 묶음 — 보유 평가금액 칸은 이 묶음의 보유수량 × 기준가 합(10-28). */
const PNL = { unrealized: { market_value: '79616540', as_of: '2026-10-28T03:20:41Z', source: 'BROKER_HOLDINGS_AT_MARK', blank_reason: null } } as unknown as AccountPnl;

type Loose = Record<string, any>; // eslint-disable-line @typescript-eslint/no-explicit-any

const figure = (amount: string | null, why: unknown = null, over: Loose = {}): Loose => ({
  amount,
  as_of: amount === null ? null : '2026-10-28T03:20:41Z',
  source: 'X',
  blank_reason: amount === null ? why : null,
  ...over,
});

/** 2026-10-28 12:20 KST 국장 모의 계좌의 실측 값(총평가 97,303,955 · 걸린 매수 3건 17,676,584 · 주문가능 11,585). */
const capital = (over: Loose = {}): Loose => ({
  currency: 'KRW',
  total_eval: figure('97303955'),
  holdings_value: figure('79616540'),
  invested: figure('80184620'),
  working_buys: { ...figure('17676584'), count: 3 },
  addbuy_reserved: figure('5000'),
  addbuy_unfunded: figure('0'),
  free_cash: figure('6585'),
  plan_lots: 2,
  check: { gap: '-754' },
  basis: '신규 진입 가능 + 추매 예약 = 러너가 판단한 현금',
  ...over,
});

const account = (cap: Loose | null, why: string | null = null) => {
  const env = structuredClone(fixtureTopic('a', 'runtimeAccountKr')) as Loose;
  env.data.capital = cap;
  env.data.capital_blank_reason = why;
  return parseRuntimeAccount(env).data;
};

describe('자금 — 서버 capital 그대로', () => {
  it('PC = 보유 평가금액 · 투입 금액(매입) · 추매 예약 · 걸린 매수 주문(건수) · 신규 진입 가능 — 단위만 붙인 서버 값(총평가금액은 위 큰 숫자)', () => {
    const d = account(capital());
    expect(d.capital?.working_buys.count).toBe(3);
    expect(d.capital?.total_eval.amount).toBe('97303955');
    expect(capCells(d.capital!, false, PNL)).toEqual([
      { label: '보유 평가금액', value: '79,616,540', unit: '원', why: null, extra: null },
      { label: '투입 금액(매입)', value: '80,184,620', unit: '원', why: null, extra: null },
      { label: '추매 예약', value: '5,000', unit: '원', why: null, extra: null },
      { label: '걸린 매수 주문', value: '17,676,584', unit: '원', why: null, extra: '3건' },
      { label: '신규 진입 가능', value: '6,585', unit: '원', why: null, extra: null },
    ]);
  });

  it('계좌 손익 묶음이 있으면 보유 평가 = 묶음의 보유수량 × 기준가 합(보유 표 평가금액 열 · 평가손익과 같은 기준가, 10-28)', () => {
    const d = account(capital({}));
    const pnl = { unrealized: { market_value: '72766500', as_of: '2026-10-28T05:35:37Z', source: 'BROKER_HOLDINGS_AT_MARK', blank_reason: null } } as unknown as AccountPnl;
    expect(capCells(d.capital!, false, pnl)[0]).toMatchObject({ label: '보유 평가금액', value: '72,766,500', why: null });
    const blank = { unrealized: { market_value: null, as_of: null, source: 'BROKER_HOLDINGS_AT_MARK', blank_reason: '기준가 없는 보유 1개 — 보유 합계를 싣지 않음' } } as unknown as AccountPnl;
    expect(capCells(d.capital!, true, blank)[0]).toMatchObject({ value: null, why: '기준가 없는 보유 1개' });
  });

  it('폰 = 짧은 이름 · 추매 부족은 0 보다 클 때만', () => {
    const d = account(capital({ addbuy_unfunded: figure('1250000') }));
    const cells = capCells(d.capital!, true, PNL);
    expect(cells.map((c) => c.label)).toEqual(['보유 평가', '투입 금액(매입)', '추매 예약', '걸린 매수', '신규 진입 가능', '추매 부족']);
    expect(cells.at(-1)).toMatchObject({ value: '1,250,000', unit: '원' });
  });

  it('값이 없는 칸 = 사유 머리말(숫자 0 이 아님) — 러너 상태 파일 없음 · 증권사 응답 없음', () => {
    const why = { code: 'NOT_READY', text: '러너가 기동 뒤 아직 이 계좌를 읽지 않음' };
    const d = account(
      capital({
        free_cash: figure(null, why),
        addbuy_reserved: figure(null, why),
        addbuy_unfunded: figure(null, why),
        invested: figure(null, { code: 'UNJUDGEABLE', text: '증권사 현금 응답 없음 — execd 미기동', input: 'x', quality: '값 없음' }),
      }),
    );
    const cells = capCells(d.capital!, false, PNL);
    const by = (label: string) => cells.find((c) => c.label === label)!;
    expect(by('신규 진입 가능')).toMatchObject({ value: null, why: '러너가 기동 뒤 아직 이 계좌를 읽지 않음' });
    expect(by('투입 금액(매입)').value).toBeNull();
    expect(by('투입 금액(매입)').why).toContain('증권사 현금 응답 없음');
    expect(cells.some((c) => c.value === '0')).toBe(false);
    // 부족 값을 모르면 칸을 만들지 않는다(0 보다 큰지 알 수 없음).
    expect(cells.map((c) => c.label)).not.toContain('추매 부족');
  });

  it('러너가 장부 현금으로 판단(장 마감 뒤 증권사 조회 만료) — 계획 칸은 값을 그대로 두고, 그 기준은 줄 하나', () => {
    const d = account(capital({ plan_cash_basis: 'LEDGER' }));
    expect(capCells(d.capital!, false, PNL).find((c) => c.label === '신규 진입 가능')).toMatchObject({ value: '6,585', extra: null });
    expect(capCarried(d.capital!)).toBe('추매 예약 · 신규 진입 가능 — 마지막 조회 기준');
    expect(capCarried(account(capital({ plan_cash_basis: 'BROKER_ORDERABLE' })).capital!)).toBeNull();
    // 옛 서버(칸 없음)는 기준을 모름 — 줄을 만들지 않는다.
    expect(capCarried(account(capital()).capital!)).toBeNull();
  });

  it('미장 = 달러 소수 둘째 자리', () => {
    const d = account(capital({ currency: 'USD', free_cash: figure('45823.41') }));
    expect(capCells(d.capital!, false, PNL).find((c) => c.label === '신규 진입 가능')).toMatchObject({ value: '45,823.41', unit: 'USD' });
  });

  it('옛 서버(블록 없음) · 빈 블록 · 형식 어긋남 — 모델은 살리고 사유', () => {
    const env = structuredClone(fixtureTopic('a', 'runtimeAccountKr')) as Loose;
    delete env.data.capital;
    delete env.data.capital_blank_reason;
    expect(parseRuntimeAccount(env).data.capital_blank_reason).toContain('옛 서버');
    expect(account(null, '이 시장의 계좌를 정하지 못함')).toMatchObject({ capital: null, capital_blank_reason: '이 시장의 계좌를 정하지 못함' });
    const bad = account(capital({ free_cash: { amount: null, as_of: null, source: 'X', blank_reason: null } }));
    expect(bad.capital).toBeNull();
    expect(bad.capital_blank_reason).toContain('형식이 어긋남');
  });

  it('생산자 골든(계좌 · 포트폴리오) — 둘 다 capital 을 싣고, 러너 상태 파일이 없는 고정값은 칸마다 사유', () => {
    const acc = parseRuntimeAccount(structuredClone(fixtureTopic('a', 'runtimeAccountKr'))).data;
    const pf = parseRuntimeDetail('portfolio', fixtureRuntime('a', { kind: 'portfolio', market: 'KR' })).data as RuntimePortfolioData;
    for (const cap of [acc.capital, pf.capital]) {
      expect(cap).not.toBeNull();
      expect(cap!.free_cash.amount).toBeNull();
      expect(cap!.free_cash.blank_reason).toContain('러너 모의 계좌 상태 파일 없음');
      expect(cap!.basis).toContain('신규 진입 가능 + 추매 예약');
      // 대조 칸의 주문가능현금(포트폴리오 띠의 '현금') — 골든은 증권사 응답이 없어 빈칸 + 사유(0 이 아님).
      expect(cap!.orderable_cash).toBeNull();
      expect(cap!.orderable_cash_blank_reason).toContain('증권사 주문가능현금 없음');
    }
  });

  it('대조 칸 — 같은 증권사 응답의 주문가능현금 · 러너 판단 현금과의 차이를 그대로 읽고, 옛 서버(check 없음)는 셋 다 null', () => {
    const d = account(capital({ check: { orderable_cash: '18487798', plan_cash_vs_orderable: '-1200', gap: '-754' } }));
    expect(d.capital).toMatchObject({ orderable_cash: '18487798', orderable_cash_blank_reason: null, plan_cash_vs_orderable: '-1200' });
    const old = account(capital({ check: undefined }));
    expect(old.capital).toMatchObject({ orderable_cash: null, orderable_cash_blank_reason: null, plan_cash_vs_orderable: null });
  });
});
