/**
 * 모의투자 탭의 계약 몫 — 입력은 Rust 생산자 골든(runtime_account_kr/us, 기본 = 그 시장 Shadow 계좌)이고, 모의 계좌 응답은 그
 * 골든 복사본에 서버가 `?account=` 로 싣는 필드 모양(계좌 선택 · broker 자리)을 바꿔 넣어 본다.
 */
import { describe, expect, it } from 'vitest';
import { fixtureTopic } from '../../fixtures/index';
import { accountPath, paperAccounts, parseAccountList, parsePaperBook, undeterminedAccounts, venueWord, type VenueAccount } from './paper';

type Loose = Record<string, any>;

const golden = (id: 'runtimeAccountKr' | 'runtimeAccountUs'): Loose => structuredClone(fixtureTopic('a', id)) as Loose;

const BROKER_NULLS = { broker_cash: null, broker_cash_as_of: null, broker_order_id: null, unknown_orders: null, reconcile_divergence: null };

describe('모의투자 계좌 선택', () => {
  it('기본 모델(골든)은 그 시장 Shadow 계좌를 고르고 계좌 목록 · 실행 장소를 싣는다 — Shadow 장부의 broker 자리는 null + 사유', () => {
    const kr = parseAccountList(golden('runtimeAccountKr'));
    expect(kr.account_id).toBe('KR-ACCT-1');
    expect(kr.accounts).toEqual([
      expect.objectContaining({ market: 'KR', account_id: 'KR-ACCT-1', venue_kind: 'SHADOW', execution_mode: 'SHADOW' }),
    ]);
    expect(kr.broker).toBeNull();
    expect(kr.broker_blank_reason).toMatch(/Shadow/);
    const us = parseAccountList(golden('runtimeAccountUs'));
    expect(us.accounts?.map((a) => [a.account_id, a.venue_kind])).toEqual([['US-ACCT-1', 'SHADOW']]);
    // Shadow 만 있으면 모의 계좌 없음(빈 상태).
    expect(paperAccounts([kr.accounts ?? [], us.accounts ?? []])).toEqual([]);
  });

  it('모의 계좌는 서버 venue_kind 로만 고른다 — 이름이 PAPER 여도 UNKNOWN 은 모의 목록이 아니라 미확인 목록', () => {
    const row = (account_id: string, venue_kind: string): VenueAccount => ({
      market: 'KR',
      account_id,
      venue_kind,
      execution_mode: null,
      execution_mode_source: null,
      blank_reason: null,
    });
    const lists = [[row('KR-ACCT-1', 'SHADOW'), row('KR-PAPER-1', 'UNKNOWN'), row('KR-X', 'KIS_PAPER')]];
    expect(paperAccounts(lists).map((a) => a.account_id)).toEqual(['KR-X']);
    expect(undeterminedAccounts(lists).map((a) => a.account_id)).toEqual(['KR-PAPER-1']);
  });

  it('계좌 지정 응답: 장부는 §16 가드 그대로, broker 자리는 값이 없으면 null(사유는 gaps)', () => {
    const env = golden('runtimeAccountKr');
    env.data.account_id = 'KR-PAPER-1';
    env.data.account.account_id = 'KR-PAPER-1';
    env.data.accounts = [
      { account_id: 'KR-ACCT-1', venue_kind: 'SHADOW', execution_mode: 'SHADOW', execution_mode_source: 'ORDERS', blank_reason: null },
      { account_id: 'KR-PAPER-1', venue_kind: 'KIS_PAPER', execution_mode: 'PAPER', execution_mode_source: 'RUNTIME_HEARTBEAT', blank_reason: null },
    ];
    env.data.broker = { ...BROKER_NULLS };
    env.data.broker_blank_reason = null;
    env.data.gaps = [...env.data.gaps.filter((g: Loose) => g.field !== 'broker_account'), { field: 'broker_cash', reason: '원천 없음' }];
    const book = parsePaperBook(env);
    expect(book.env.data.account?.account_id).toBe('KR-PAPER-1');
    expect(book.selection.account_id).toBe('KR-PAPER-1');
    expect(book.selection.broker).toEqual(BROKER_NULLS);
    expect(paperAccounts([book.selection.accounts ?? []]).map((a) => a.account_id)).toEqual(['KR-PAPER-1']);
  });

  it('계좌 목록을 싣기 전 서버 응답은 깨지지 않고 목록 null(계약 공백)', () => {
    const env = golden('runtimeAccountKr');
    delete env.data.accounts;
    delete env.data.account_id;
    delete env.data.broker;
    delete env.data.broker_blank_reason;
    const sel = parseAccountList(env);
    expect(sel.accounts).toBeNull();
    expect(sel.account_id).toBeNull();
    expect(sel.broker).toBeNull();
  });

  it('주소와 자연어', () => {
    expect(accountPath('KR')).toBe('/api/v1/runtime/account?market=KR');
    expect(accountPath('KR', 'KR-PAPER-1')).toBe('/api/v1/runtime/account?market=KR&account=KR-PAPER-1');
    expect(venueWord('KIS_PAPER')).toBe('KIS 모의투자');
    expect(venueWord('PRODUCTION_LIVE')).toBe('실거래');
    expect(venueWord('ZZZ')).toBe('ZZZ');
  });
});
