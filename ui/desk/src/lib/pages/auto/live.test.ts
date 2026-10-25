import { describe, expect, it } from 'vitest';
import {
  approvalOf,
  backupRestoreText,
  backupRestoreTip,
  blockedPrerequisites,
  capsLines,
  liveAccountsPath,
  parseLiveAccountsModel,
  tossAccountTotal,
} from './live';

// 서버 `runtime/live.rs` account_row 의 모양 — 칸의 빈 사유는 {code,text} 객체로 오고 가드가 문장으로 바꾼다.
const why = (text: string) => ({ code: 'NOT_APPLICABLE', text });
const CODES = [
  'LIVE_VENUE_UNDECLARED',
  'LIVE_ORDER_FEATURE_ABSENT',
  'LIVE_CREDENTIALS_UNREADABLE',
  'LIVE_BROKER_TRUTH_UNMATCHED',
  'LIVE_RECONCILE_OPEN',
  'LIVE_CREDENTIAL_OWNERSHIP_UNMET',
];

function envelope(account: Record<string, unknown>) {
  return {
    schema: 'ui.runtime_live_accounts.v1',
    snapshot_id: '0123456789abcdef',
    generated_at: '2026-10-14T09:00:00Z',
    source: { kind: 'RUNTIME', files: [] },
    data: {
      status: 'DECLARED',
      blank_reason: null,
      prerequisites: CODES,
      forced_stop: null,
      forced_stop_blank_reason: { code: 'NOT_APPLICABLE', text: '강제 정지 기록 없음' },
      accounts: [account],
      declaration_defects: [],
      produced_at: '2026-10-14T08:59:50Z',
      gaps: [{ field: 'account_pnl', reason: '자동매매 모델에서' }],
    },
  };
}

const account = {
  account_id: 'KR-LIVE-1',
  market: 'KR',
  currency: 'KRW',
  venue: 'TOSS',
  fee_schedule: 'toss-kr-2026',
  declared_by: 'operator',
  order_notional_cap: '2000000',
  daily_new_risk_cap: '5000000',
  reported: true,
  venue_state: 'ENABLED',
  reason_code: null,
  reason_code_blank_reason: why('거래처가 열려 있음'),
  approval: 'OFF',
  approval_command_id: null,
  approval_command_id_blank_reason: why('켜기 · 끄기 명령이 한 번도 없음'),
  approval_since: null,
  approval_since_blank_reason: why('켜기 · 끄기 명령이 한 번도 없음'),
  prerequisites: CODES.map((code) => ({
    code,
    state: code === 'LIVE_RECONCILE_OPEN' ? 'BLOCKED' : 'MET',
    blank_reason: null,
  })),
  new_risk_ready: false,
  order_capability: true,
  channel_connected: true,
  account_truth: 'HEALTHY',
  token_rejected_at: null,
  token_rejected_at_blank_reason: why('증권사가 토큰을 거절하지 않음'),
  account_answered_at: '2026-10-14T08:59:40Z',
  orders_listed_at: '2026-10-14T08:59:41Z',
  degraded: [],
  manual_intervention: [],
  operator_notices: ['BACKUP_STOP_FOREIGN: conditional c-9 on 005930'],
  working_buys: [{ intent_id: 'i-1', order_id: 'toss:7', state: 'ACK', cancel_sent: true }],
  backup_stops: [{ lot_key: 'L1' }],
  backup_outcomes: [
    { outcome: 'MOVED', symbol: '005930', from: '68000', to: '69500' },
    { outcome: 'RENEWED', symbol: '005930', expire_date: '2026-11-13' },
  ],
  broker_cash: null,
  broker_cash_blank_reason: 'execd 가 아직 브로커 현금을 러너에 게시하지 않음',
  freshness: 'FRESH',
  freshness_reason: null,
  blank_reason: null,
};

describe('실거래 계좌 모델(ui.runtime_live_accounts.v1)', () => {
  it('집행이 적은 차단과 켜기 판독을 그대로 옮긴다', () => {
    const got = parseLiveAccountsModel(envelope(account)).data;
    const a = got.accounts[0];
    expect(got.prerequisites).toEqual(CODES);
    expect(approvalOf(a)).toBe('OFF');
    expect(blockedPrerequisites(a).map((p) => p.code)).toEqual(['LIVE_RECONCILE_OPEN']);
    expect(a.backup_stops).toBe(1);
    expect(a.reasons.approval_since).toBe('켜기 · 끄기 명령이 한 번도 없음');
    expect(a.order_notional_cap).toBe('2000000');
  });
  it('집행이 적지 않은 계좌는 미보고, 모르는 전제 조건 상태 · 승인 값은 거부', () => {
    const silent = { ...account, reported: false, approval: null, approval_blank_reason: why('상태 파일 없음') };
    expect(approvalOf(parseLiveAccountsModel(envelope(silent)).data.accounts[0])).toBe('NOT_REPORTED');
    expect(() => parseLiveAccountsModel(envelope({ ...account, approval: 'MAYBE' }))).toThrow();
    const odd = { ...account, prerequisites: [{ code: CODES[0], state: 'PARTLY', blank_reason: null }] };
    expect(() => parseLiveAccountsModel(envelope(odd))).toThrow();
  });
  it('안전 감사 6차 — 익절 주문 · 예비 손절 복원 대기를 그대로, 옛 집행의 파일 · 정지 기록은 없음과 그 까닭', () => {
    const touching = {
      ...account,
      working_touch_orders: [{ intent_id: 'pm:KR-LIVE-1:L-1:HUMAN_TP:1', order_id: 'toss:8', state: 'PENDING_CANCEL', cancel_sent: true }],
      backup_restore_pending: [
        { account_id: 'KR-LIVE-1', symbol: '005930', since_ns: 1, lots: [{ lot_key: 'pos-1', qty: '100', stop: '70000' }], backup: null },
      ],
    };
    const a = parseLiveAccountsModel(envelope(touching)).data.accounts[0];
    expect(a.working_touch_orders?.[0].order_id).toBe('toss:8');
    expect(a.backup_restore_pending).toEqual([
      { symbol: '005930', account_id: 'KR-LIVE-1', lots: [{ lot_key: 'pos-1', qty: '100', stop: '70000' }], backup: null },
    ]);
    // 종목만 적던 옛 집행의 파일 — 로트는 null, 말이 그렇다고 한다.
    const bare = parseLiveAccountsModel(envelope({ ...touching, backup_restore_pending: ['005930'] })).data.accounts[0];
    expect(bare.backup_restore_pending).toEqual([{ symbol: '005930', account_id: null, lots: null, backup: null }]);
    expect(backupRestoreText(bare.backup_restore_pending![0])).toContain('옛 집행');
    const older = parseLiveAccountsModel(envelope(account)).data.accounts[0];
    expect(older.working_touch_orders).toBeNull();
    expect(older.backup_restore_pending).toBeNull();

    const stopped = envelope(account);
    (stopped.data as Record<string, unknown>).forced_stop = {
      forced_by: 'stockctl stop',
      forced_at: '2026-10-14T09:00:00Z',
      working_buys: [],
      unknown_reason: null,
      working_touch_orders: [{ intent_id: 'pm:KR-LIVE-1:L-1:HUMAN_TP:1', account_id: 'KR-LIVE-1', order_id: 'toss:8', state: 'ACK', cancel_sent: false }],
      backup_restore_pending: [
        {
          symbol: '005930',
          account_id: 'KR-LIVE-1',
          since_ns: 1,
          lots: [{ lot_key: 'pos-1', qty: '100', stop: '70000' }],
          backup: 'WATCHING 40 share(s), trigger 67900',
        },
      ],
      touch_unknown_reason: null,
    };
    const fs = parseLiveAccountsModel(stopped).data.forced_stop;
    expect(fs?.working_touch_orders?.[0].order_id).toBe('toss:8');
    // 안전 감사 7차 후속 3: 강제 정지 기록도 로트와 예비 손절 원문까지.
    const restore = fs!.backup_restore_pending![0];
    expect(restore.symbol).toBe('005930');
    expect(restore.lots).toEqual([{ lot_key: 'pos-1', qty: '100', stop: '70000' }]);
    expect(backupRestoreText(restore)).toBe('005930(pos-1 100주 · 손절 70000 — 증권사 예비 손절이 로트만큼 서지 않음)');
    expect(backupRestoreTip([restore])).toBe('005930: WATCHING 40 share(s), trigger 67900');
    (stopped.data as Record<string, unknown>).forced_stop = {
      forced_by: 'stockctl stop',
      forced_at: '2026-10-14T09:00:00Z',
      working_buys: [],
      unknown_reason: null,
      working_touch_orders: null,
      backup_restore_pending: null,
      touch_unknown_reason: '이 기록을 쓴 실거래 집행은 익절 주문과 예비 손절 복원을 적지 않는 판 — 증권사 화면에서 확인',
    };
    const old = parseLiveAccountsModel(stopped).data.forced_stop;
    expect(old?.working_touch_orders).toBeNull();
    expect(old?.touch_unknown_reason).toContain('적지 않는 판');
  });
  it('주소', () => {
    expect(liveAccountsPath()).toBe('/api/v1/runtime/live-accounts');
  });
});

describe('신규 매수 상한 — 금액 또는 토스 평가금액의 비율(정민님 2026-10-25)', () => {
  const word = (code: string) => `말:${code}`;
  const share = {
    ...account,
    order_notional_cap: null,
    order_notional_cap_blank_reason: why('상한이 토스 평가금액(현금 + 보유 평가)의 비율 — 지금 금액은 caps_now'),
    daily_new_risk_cap: null,
    daily_new_risk_cap_blank_reason: why('상한이 토스 평가금액(현금 + 보유 평가)의 비율 — 지금 금액은 caps_now'),
    cap_rule: { form: 'SHARE', per_order_ppm: 300000, daily_ppm: 1000000, per_order_pct: '30', daily_pct: '100' },
  };
  const now = (caps: Record<string, unknown>) => ({
    ...share,
    caps_now: {
      basis: '1000000', basis_at: '2026-10-14T08:59:40Z', per_order: '300000', daily: '1000000',
      daily_sent: '0', daily_left: '1000000', zero: false, refused_code: null, refused_detail: null, ...caps,
    },
  });
  const parse = (a: Record<string, unknown>) => parseLiveAccountsModel(envelope(a)).data.accounts[0];

  it('금액 형태(옛 서버 포함)는 두 금액 그대로', () => {
    expect(capsLines(parse(account), word)).toEqual({ rule: '1회 상한 2,000,000원 · 하루 상한 5,000,000원', now: null });
    const amount = { ...account, cap_rule: { form: 'AMOUNT', per_order: '2000000', daily: '5000000' }, caps_now: null };
    expect(capsLines(parse(amount), word).rule).toBe('1회 상한 2,000,000원 · 하루 상한 5,000,000원');
  });
  it('비율 형태는 비율과 집행이 지금 잡는 금액', () => {
    const a = parse(now({}));
    expect(a.order_notional_cap).toBeNull();
    expect(a.cap_rule?.form).toBe('SHARE');
    expect(a.caps_now?.per_order).toBe('300000');
    const got = capsLines(a, word);
    expect(got.rule).toBe('상한 — 토스 계좌 전체 평가금액(국장 · 미장 함께, 현금 + 보유 평가)의 1회 30% · 하루 100%(하루 상한은 두 시장이 나눠 씀)');
    expect(got.now).toContain('토스 계좌 전체 평가금액 1,000,000원');
    expect(got.now).toContain('평가금액 1,000,000원');
    expect(got.now).toContain('1회 300,000원 · 오늘 남은 1,000,000원');
  });
  it('평가금액 0 = 입금 전, 상한 0 — 오류가 아니라 사실', () => {
    const got = capsLines(parse(now({ basis: '0', per_order: '0', daily: '0', daily_left: '0', zero: true })), word);
    expect(got.now).toContain('평가금액 0원');
    expect(got.now).toContain('입금 전이라 상한 0, 신규 매수 없음(오류 아님)');
  });
  it('하루 상한을 다 쓰면 그 사실, 셀 수 없으면 그 코드의 말, 집행이 안 적었으면 빈 사유', () => {
    expect(capsLines(parse(now({ daily_sent: '1000000', daily_left: '0', zero: true })), word).now).toContain('오늘 하루 상한을 다 씀');
    const refused = now({ basis: null, basis_at: null, per_order: null, daily: null, daily_left: null, refused_code: 'LIVE_CAP_BASIS_STALE', refused_detail: 'x' });
    expect(capsLines(parse(refused), word).now).toBe('지금 신규 매수 막힘 — 말:LIVE_CAP_BASIS_STALE');
    const blank = { ...share, caps_now: null, caps_now_blank_reason: why('거래처가 열리지 않음') };
    expect(capsLines(parse(blank), word).now).toBe('지금 금액 — 거래처가 열리지 않음');
  });
  it('모르는 상한 형태는 거부', () => {
    expect(() => parse({ ...share, cap_rule: { form: 'MAYBE' } })).toThrow();
  });
  it('토스 계좌 전체 평가는 한 줄 — 국장 계좌 값(원), 두 계좌를 더하지 않음(F25 M3)', () => {
    const kr = parse(now({ basis: '1000000' }));
    const us = { ...parse(now({ basis: '720.00' })), account_id: 'US-LIVE-1', market: 'US' as const, currency: 'USD' };
    const got = tossAccountTotal([us, kr]);
    expect(got?.account.account_id).toBe('KR-LIVE-1');
    expect(got?.basis).toBe('1000000');
    expect(tossAccountTotal([us])?.basis).toBe('720.00');
    expect(tossAccountTotal([parse(account)])).toBeNull();
  });
});
