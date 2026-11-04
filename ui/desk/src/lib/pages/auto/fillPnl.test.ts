/**
 * 체결 기록의 실현손익 글자(정민님 10-27). 입력은 Rust 생산자 골든(계좌 응답)의 체결 행 사본 — 서버가 싣는 칸(`realized` ·
 * `realized_pct` · `realized_basis` · 사유 · `restated`)을 그 모양 그대로 넣어 가드를 지나게 한 뒤 글자를 본다.
 */
import { describe, expect, it } from 'vitest';
import { fixtureTopic } from '../../fixtures/index';
import { parseRuntimeAccount, type FillRow } from '../../data/runtime';
import { decimalSum, fillPnl, groupPnl, NO_FILL_ROW_PNL, outcomeOf, pctText, priceRestated, restatedLine } from './fillPnl';

type Loose = Record<string, any>;

/** 골든 국장 계좌 응답의 체결 행 하나를 `patch` 로 고쳐 가드로 읽는다. */
function fill(patch: Loose): FillRow {
  const raw = structuredClone(fixtureTopic('a', 'runtimeAccountKr')) as Loose;
  const row = raw.data.fills[0];
  for (const key of ['realized', 'realized_pct', 'realized_basis', 'restated', 'outcome', 'outcome_band_pct']) {
    delete row[key];
    delete row[`${key}_blank_reason`];
  }
  delete row.realized_pct_blank_reason;
  Object.assign(row, patch);
  return parseRuntimeAccount(raw).data.fills![0];
}

const sell = (realized: string, pct: string | null, basis: string) =>
  fill({ side: 'SELL', realized, realized_pct: pct, realized_basis: basis, ...(pct === null ? { realized_pct_blank_reason: { code: 'UNJUDGEABLE', text: '닫은 주식의 원가가 0 — 손익률을 낼 수 없음', input: 'runtime.sqlite execution_lot_events', quality: '원가 0' } } : {}) });

describe('매도 체결 한 건 — 금액 · 손익률, 이익 빨강 · 손실 파랑', () => {
  it('이익(국장 원)', () => {
    const f = sell('555', '9.20', '6030');
    expect(fillPnl(f, 'KRW')).toEqual({ text: '+555원 · +9.2%', tone: 'up', why: null, tip: null });
  });

  it('손실(국장 원) — 빼기 표시는 −', () => {
    expect(fillPnl(sell('-285', '-4.73', '6030'), 'KRW')).toMatchObject({ text: '−285원 · −4.7%', tone: 'down' });
  });

  it('미장 달러 — 원장 네 자리 값을 둘째 자리로', () => {
    expect(fillPnl(sell('123.4500', '5.23', '2360.0000'), 'USD')?.text).toBe('+123.45 USD · +5.2%');
  });

  it('손익률만 비면 금액만 + 그 사유는 툴팁', () => {
    expect(fillPnl(sell('12', null, '0'), 'KRW')).toEqual({ text: '+12원', tone: 'up', why: null, tip: '닫은 주식의 원가가 0 — 손익률을 낼 수 없음' });
  });

  it('원장이 답하지 못한 매도 — 0 이 아니라 사유 머리(화면) · 전문(툴팁)', () => {
    const why = '주문에 귀속되지 않은 체결 — 러너 로트 원장에 반영되지 않아 실현손익 없음';
    const reason = { code: 'UNJUDGEABLE', text: why, input: 'execution.sqlite fills attribution', quality: 'UNKNOWN_RECONCILED' };
    const f = fill({ side: 'SELL', realized: null, realized_blank_reason: reason, realized_pct: null, realized_pct_blank_reason: reason, realized_basis: null, realized_basis_blank_reason: reason });
    expect(f.realized).toBeNull();
    expect(fillPnl(f, 'KRW')).toEqual({ text: null, tone: null, why: '주문에 귀속되지 않은 체결', tip: why });
  });

  it('매수 · 이 칸을 싣지 않는 응답(포지션 · 시간선 · 이전 서버)은 줄을 그리지 않는다', () => {
    const buy = fill({ realized: null, realized_blank_reason: { code: 'NOT_APPLICABLE', text: '매수 체결 — 실현손익은 매도 체결에만 있음' } });
    expect(fillPnl(buy, 'KRW')).toBeNull();
    const old = fill({ side: 'SELL' });
    expect(old.realized).toBeNull();
    expect(old.restated).toBeNull();
    expect(fillPnl(old, 'KRW')).toBeNull();
  });
});

describe('매도 결과 — 서버 outcome 이 큰 말(정민님 11-03 "tp1근처면 익절 평단 근처면 본절")', () => {
  const sold = (outcome: string, pct: string) => fill({ side: 'SELL', realized: '540', realized_pct: pct, realized_basis: '200029', outcome, outcome_band_pct: '0.50' });

  it('익절 빨강 · 본절 무채색 · 손절 파랑 — 근거는 실현 손익률과 본절 폭(툴팁)', () => {
    expect(outcomeOf(sold('TAKE_PROFIT', '9.20'))).toMatchObject({ code: 'TAKE_PROFIT', word: '익절', tone: 'up' });
    expect(outcomeOf(sold('STOP_LOSS', '-4.73'))).toMatchObject({ code: 'STOP_LOSS', word: '손절', tone: 'down' });
    const be = outcomeOf(sold('BREAKEVEN', '0.27'));
    expect(be).toMatchObject({ code: 'BREAKEVEN', word: '본절', tone: null });
    expect(be?.tip).toContain('실현 +0.27%');
    expect(be?.tip).toContain('본절 폭 ±0.50%');
  });

  it('결과가 없는 매도(실현손익을 모름) · 매수 · 이전 서버는 null — 손절로 메우지 않는다', () => {
    const reason = { code: 'UNJUDGEABLE', text: '러너 로트 원장에 아직 반영되지 않은 체결 — 실현손익 계산 전', input: 'runtime.sqlite execution_lot_events', quality: '행 없음' };
    const blank = fill({ side: 'SELL', realized: null, realized_blank_reason: reason, outcome: null, outcome_blank_reason: reason });
    expect(blank.outcome).toBeNull();
    expect(blank.outcome_blank_reason).toBeTruthy();
    expect(outcomeOf(blank)).toBeNull();
    expect(outcomeOf(fill({ side: 'BUY', outcome: null }))).toBeNull();
    expect(outcomeOf(fill({ side: 'SELL' }))).toBeNull();
  });

  it('모르는 결과 코드의 행은 가드가 뺀다(결함 행 — 다른 말로 짐작하지 않는다)', () => {
    const raw = structuredClone(fixtureTopic('a', 'runtimeAccountKr')) as Loose;
    const row = raw.data.fills[0];
    Object.assign(row, { side: 'SELL', outcome: 'WIN' });
    const fills = parseRuntimeAccount(raw).data.fills ?? [];
    expect(fills.some((f) => f.fill_id === row.fill_id)).toBe(false);
  });
});

describe('이어지는 매도 묶음 — Σ 금액 · Σ 실현손익 ÷ Σ 원가', () => {
  it('두 건의 합(같은 식)', () => {
    const a = sell('555', '9.20', '6030');
    const b = sell('-285', '-4.73', '6030');
    // 270 ÷ 12,060 = 2.24 %.
    expect(groupPnl([a, b], 'KRW')).toEqual({ text: '+270원 · +2.2%', tone: 'up', why: null, tip: null });
  });

  it('한 건이라도 값이 없으면 묶음 값을 내지 않고 그 건의 사유', () => {
    const reason = { code: 'UNJUDGEABLE', text: '러너 로트 원장에 아직 반영되지 않은 체결 — 실현손익 계산 전', input: 'runtime.sqlite execution_lot_events', quality: '행 없음' };
    const blank = fill({ side: 'SELL', realized: null, realized_blank_reason: reason });
    expect(groupPnl([sell('555', '9.20', '6030'), blank], 'KRW')).toMatchObject({ text: null, why: '러너 로트 원장에 아직 반영되지 않은 체결' });
  });

  it('정확한 10진 합 · 손익률 글자', () => {
    expect(decimalSum(['1.25', '-0.0050', '3'])).toBe('4.2450');
    expect(decimalSum(['-1', '0.5'])).toBe('-0.5');
    expect(pctText('-0.004', 2)).toBe('0.00%');
    expect(pctText('12.3456', 2)).toBe('+12.35%');
    expect(NO_FILL_ROW_PNL.why).toBe('체결 기록 없음');
  });
});

describe('원장이 정정한 체결 — 원장의 체결가 · 수수료, 기록 원본은 시트 줄', () => {
  it('PAX 모양(집행 장부 100,000.0000 · 수수료 72,593.34 → 원장 10.0000 · 7.3155)', () => {
    const source = '정민님 2026-10-27 승인(정정 기록 추가). PAX PROTECTIVE_STOP SELL 288 …';
    const f = fill({
      side: 'SELL',
      price: '10.0000',
      fee: '7.3155',
      restated: { price: '100000.0000', fee: '72593.34', reason: '증권사 기록으로 체결가 · 수수료 정정', source, observed_at: '2026-10-27T06:00:00.000000Z', applied_at: '2026-10-27T07:00:00.000000Z' },
    });
    expect(f.price).toBe('10.0000');
    const usd = (v: string) => Number(v).toLocaleString('ko-KR', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
    const line = restatedLine(f.restated!, usd, usd, () => '10.27 16:00');
    expect(line.value).toBe('기록 원본 100,000.00 · 수수료 72,593.34 (증권사 기록으로 체결가 · 수수료 정정)');
    // 근거 원문(코드가 섞임)은 툴팁에만.
    expect(line.value).not.toContain('PROTECTIVE_STOP');
    expect(line.hint).toBe(`정정 10.27 16:00\n${source}`);
    // 체결가가 바뀐 정정 = 배지.
    expect(priceRestated(f.price, f.restated)).toBe(true);
  });

  it('수수료만 정정된 체결은 배지 없음 — 상세에만(O-29 11-04: 100건 중 90건이 수수료 정정)', () => {
    const f = fill({
      side: 'SELL',
      price: '46200',
      fee: '532',
      restated: { price: '46200', fee: '1583', reason: '증권사 기록으로 수수료 정정', source: 'VTTC8434R', observed_at: null, applied_at: null },
    });
    expect(priceRestated(f.price, f.restated)).toBe(false);
    expect(priceRestated('46200.0000', f.restated)).toBe(false);
    expect(priceRestated(f.price, null)).toBe(false);
  });
});
