/**
 * 모의투자 탭의 계약 몫 — 입력은 Rust 생산자 골든(runtime_account_kr/us, 기본 = 그 시장 Shadow 계좌)이고, 모의 계좌 응답은 그
 * 골든 복사본에 서버가 `?account=` 로 싣는 필드 모양(계좌 선택 · broker 자리)을 바꿔 넣어 본다.
 */
import { describe, expect, it } from 'vitest';
import { ContractError } from '../../data/guard';
import { fixtureTopic, goldenEnvelope } from '../../fixtures/index';
import paperGolden from '../../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_paper_kr.json';
import compareGolden from '../../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_venue_compare_kr.json';
import runnerGolden from '../../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_paper_accounts_kr.json';
import runnerNoneGolden from '../../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_paper_accounts_none.json';
import runnerRestatedGolden from '../../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_paper_accounts_restated.json';
import {
  COMPARE_SCHEMA,
  PAPER_ACCOUNTS_SCHEMA,
  PAPER_SCHEMA,
  accountPath,
  comparePath,
  conditionText,
  paperAccounts,
  paperAccountsPath,
  paperPath,
  parseAccountList,
  parseCompareModel,
  parsePaperAccountsModel,
  parsePaperBook,
  parsePaperModel,
  runnerRow,
  signedText,
  undeterminedAccounts,
  unlistedRunnerAccounts,
  venueWord,
  type VenueAccount,
} from './paper';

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

// ── 2단계(DESK2): ui.runtime_paper.v1 · ui.runtime_venue_compare.v1 — 입력은 Rust 생산자 골든(surface_runtime.rs) ──

type GoldenArg = Parameters<typeof goldenEnvelope>[3];
const RUNTIME_NOW = '2023-11-14T22:13:21Z';
const paperEnv = (): Loose => structuredClone(goldenEnvelope(PAPER_SCHEMA, 'f1a0c3e5b7d91b01', RUNTIME_NOW, paperGolden as GoldenArg)) as Loose;
const compareEnv = (): Loose => structuredClone(goldenEnvelope(COMPARE_SCHEMA, 'f1a0c3e5b7d91b02', RUNTIME_NOW, compareGolden as GoldenArg)) as Loose;

describe('모의 계좌 모델(ui.runtime_paper.v1)', () => {
  it('생산자 골든 그대로: execd 상태 · 브로커 현금 · 수상 조건은 서버 값', () => {
    const d = parsePaperModel(paperEnv()).data;
    expect(d.account_id).toBe('KR-PAPER-1');
    expect(d.venue.status).toBe('REPORTED');
    expect(d.venue.state).toBe('ENABLED');
    expect(d.venue.file?.freshness).toBe('FRESH');
    expect(d.broker_cash?.orderable_cash).toBe('95000000');
    expect(d.broker_cash?.deposit).toBe('96000000');
    expect(d.broker_cash?.usable_now).toBe(true);
    const c = d.contest!;
    expect(c.api_orders.value).toBe(1);
    expect(c.trading_days.dates).toEqual(['2026-10-13', '2026-10-14']);
    expect(c.trade_amount.total).toBe('31500');
    expect(c.trade_amount.definition_uncertain).toMatch(/\[U\]/);
    // 목록이 없으면 종목수는 계산 불가 — 0 이 아니라 null.
    expect(c.symbols.status).toBe('NOT_READY');
    expect(c.symbols.value).toBeNull();
    expect(c.return.status).toBe('NOT_READY');
    expect(c.return.return_pct).toBeNull();
    expect(c.return.deposit.value).toBe('96000000');
    expect(d.unknown_orders?.map((u) => u.source)).toContain('VENUE_MANUAL_INTERVENTION');
    expect(d.reconcile_divergence?.map((r) => r.reconcile_id).sort()).toEqual(['rc-manual', 'rc-open']);
  });

  it('조건 표기는 서버 값 · 목표만 옮긴다 — 값이 없으면 null(화면이 사유를 그림)', () => {
    const c = parsePaperModel(paperEnv()).data.contest!;
    expect(conditionText(c.trade_amount, 'money', 'KRW')).toEqual({ value: '31,500원', target: '500,000,000원' });
    expect(conditionText(c.api_orders, '회', 'KRW')).toEqual({ value: '1회', target: '5회' });
    expect(conditionText(c.symbols, '종목', 'KRW')).toEqual({ value: null, target: '5종목' });
  });

  it('원천이 없는 응답(파일 · 선언 없음)도 깨지지 않고 null + 사유', () => {
    const env = paperEnv();
    env.data.venue = {
      status: 'NOT_DECLARED', declared: false, state: null, reason_code: null, order_capability: null, new_risk_ready: null,
      degraded: null, manual_intervention: null, universe_generation: null, notices_connected: null, account_truth: null,
      file: null, blank_reason: '모의 venue 미선언',
    };
    env.data.broker_cash = null;
    env.data.broker_cash_blank_reason = '모의 venue 미선언';
    env.data.contest = null;
    env.data.contest_blank_reason = '배포 설정에 paper 선언 없음';
    env.data.unknown_orders = null;
    env.data.unknown_orders_blank_reason = 'execution.sqlite 를 읽지 못함';
    const d = parsePaperModel(env).data;
    expect(d.venue.file).toBeNull();
    expect(d.broker_cash).toBeNull();
    expect(d.contest).toBeNull();
    expect(d.unknown_orders).toBeNull();
    expect(d.unknown_orders_blank_reason).toMatch(/execution/);
  });

  it('계약 밖 응답은 ContractError(필드 누락 · 0 대신 빈 문자열)', () => {
    const missing = paperEnv();
    delete missing.data.contest.trade_amount.target;
    expect(() => parsePaperModel(missing)).toThrow(ContractError);
    const blank = paperEnv();
    blank.data.broker_cash.deposit = '';
    expect(() => parsePaperModel(blank)).toThrow(ContractError);
  });
});

describe('Shadow 대 모의 비교(ui.runtime_venue_compare.v1)', () => {
  it('생산자 골든 그대로: 같은 시나리오 체결가 차이 · 보유 차이 · 한쪽 NAV 없으면 차이 null + 사유', () => {
    const d = parseCompareModel(compareEnv()).data;
    expect(d.shadow?.account_id).toBe('KR-ACCT-1');
    expect(d.paper.account_id).toBe('KR-PAPER-1');
    expect(d.entries).toHaveLength(1);
    expect(d.entries![0].price_diff).toBe('50.0000');
    expect(d.entries![0].price_diff_bp).toBe(500);
    expect(d.holdings![0].presence).toBe('SHADOW_ONLY');
    expect(d.paper.nav.value).toBeNull();
    expect(d.nav_diff?.value).toBeNull();
    expect(d.nav_diff?.blank_reason).toBeTruthy();
    expect(d.fills_today_diff?.value).toBe(-1);
  });

  it('Shadow 계좌가 없으면 비교 몫 전체가 null + 사유', () => {
    const env = compareEnv();
    for (const k of ['shadow', 'nav_diff', 'cash_diff', 'holdings', 'fills_today_diff', 'entries']) env.data[k] = null;
    env.data.shadow_blank_reason = '비교할 Shadow 계좌 없음';
    env.data.entries_blank_reason = '비교할 Shadow 계좌 없음';
    const d = parseCompareModel(env).data;
    expect(d.shadow).toBeNull();
    expect(d.entries).toBeNull();
    expect(d.shadow_blank_reason).toMatch(/Shadow/);
  });

  it('차이 표기 = 서버 값에 부호만', () => {
    expect(signedText('50.0000')).toBe('+50.0000');
    expect(signedText('-30')).toBe('−30');
    expect(signedText('0')).toBe('0');
    expect(signedText(-1)).toBe('−1');
    expect(signedText('30050', 'KRW')).toBe('+30,050원');
    expect(signedText(null)).toBeNull();
  });

  it('주소', () => {
    expect(paperPath('KR', 'KR-PAPER-1')).toBe('/api/v1/runtime/paper?market=KR&account=KR-PAPER-1');
    expect(comparePath('KR', 'KR-PAPER-1')).toBe('/api/v1/runtime/venue-compare?market=KR&account=KR-PAPER-1');
  });
});

// ── 러너 모의 계좌(ui.runtime_paper_accounts.v1) — 입력은 Rust 생산자 골든(surface_runtime.rs) ──

const runnerEnv = (golden: unknown): Loose =>
  structuredClone(goldenEnvelope(PAPER_ACCOUNTS_SCHEMA, 'f1a0c3e5b7d91b03', RUNTIME_NOW, golden as GoldenArg)) as Loose;

const PAPER_LISTED: VenueAccount = {
  market: 'KR',
  account_id: 'KR-PAPER-1',
  venue_kind: 'KIS_PAPER',
  execution_mode: 'PAPER',
  execution_mode_source: 'SHADOW_CONFIG',
  blank_reason: null,
};

describe('러너 모의 계좌(ui.runtime_paper_accounts.v1)', () => {
  it('모의 계좌 미선언 ① 러너 상태 파일 없음(생산자 골든) — 서버 NOT_DECLARED + 사유, 계좌 없음', () => {
    const d = parsePaperAccountsModel(runnerEnv(runnerNoneGolden)).data;
    expect(d.status).toBe('NOT_DECLARED');
    expect(d.blank_reason).toMatch(/^모의 계좌 미선언 — /);
    expect(d.blank_reason).toMatch(/paper_account_status\.json\)도 없음/);
    expect(d.accounts).toEqual([]);
    expect(d.files.map((f) => f.status)).toEqual(['MISSING']);
    expect(d.files[0].produced_at).toBeNull();
    expect(unlistedRunnerAccounts(d, [])).toEqual([]);
  });

  it('모의 계좌 미선언 ② 러너가 계좌 없음으로 다시 쓴 파일(생산자 골든) — 같은 상태, 사유에 기록 시각', () => {
    const d = parsePaperAccountsModel(runnerEnv(runnerRestatedGolden)).data;
    expect(d.status).toBe('NOT_DECLARED');
    expect(d.blank_reason).toMatch(/러너가 모의 계좌 없음으로 기록\(/);
    expect(d.accounts).toEqual([]);
    expect(d.files.map((f) => [f.status, f.accounts])).toEqual([
      ['MISSING', null],
      ['LOADED', 0],
    ]);
    expect(d.files[1].freshness).toBe('FRESH');
    expect(d.files[1].produced_at).not.toBeNull();
  });

  it('선언 · 러너 편입(생산자 골든) — 상태 · 개설 기록 · 기록 프로세스 판정은 서버 값 그대로', () => {
    const d = parsePaperAccountsModel(runnerEnv(runnerGolden)).data;
    expect(d.status).toBe('DECLARED');
    expect(d.blank_reason).toBeNull();
    const r = runnerRow(d, PAPER_LISTED)!;
    expect(r.status).toBe('REPORTED');
    expect(r.declared).toBe(true);
    expect(r.contest).toBe('hantoo_mtb_2026');
    expect(r.state).toBe('OPEN');
    expect(r.reason_code).toBeNull();
    expect(r.opening?.opening_cash).toBe('100000000');
    expect(r.opening?.deposit_source_tr).toBe('VTTC8434R');
    expect(r.opening?.held_instruments).toBe(0);
    expect(r.opening?.opened_at).not.toBeNull();
    expect(r.tradable_instruments).toBe(3);
    expect(r.file?.freshness).toBe('FRESH');
    expect(r.file?.freshness_reason).toMatch(/pid 4201/);
    expect(d.gaps.map((g) => g.field)).toEqual(['account_as_of']);
    // 시장이 다르면 같은 ID 라도 그 계좌가 아니다.
    expect(runnerRow(d, { market: 'US', account_id: 'KR-PAPER-1' })).toBeNull();
  });

  it('계좌 목록이 KIS 모의투자로 싣지 않은 러너 계좌는 따로 드러난다(데스크 · 자동매매가 어긋나는 자리)', () => {
    const d = parsePaperAccountsModel(runnerEnv(runnerGolden)).data;
    expect(unlistedRunnerAccounts(d, [PAPER_LISTED])).toEqual([]);
    expect(unlistedRunnerAccounts(d, []).map((r) => r.account_id)).toEqual(['KR-PAPER-1']);
    expect(unlistedRunnerAccounts(d, [{ ...PAPER_LISTED, market: 'US' }]).map((r) => r.account_id)).toEqual(['KR-PAPER-1']);
  });

  it('계약 밖 응답은 ContractError(필드 누락 · 선언 여부가 불리언 아님 · 개설 현금이 빈 문자열)', () => {
    const missing = runnerEnv(runnerGolden);
    delete missing.data.accounts[0].state;
    expect(() => parsePaperAccountsModel(missing)).toThrow(ContractError);
    const odd = runnerEnv(runnerGolden);
    odd.data.accounts[0].declared = 'yes';
    expect(() => parsePaperAccountsModel(odd)).toThrow(ContractError);
    const blank = runnerEnv(runnerGolden);
    blank.data.accounts[0].opening.opening_cash = '';
    expect(() => parsePaperAccountsModel(blank)).toThrow(ContractError);
  });

  it('주소는 인자 없음(모든 배포의 모의 계좌)', () => {
    expect(paperAccountsPath()).toBe('/api/v1/runtime/paper-accounts');
  });
});
