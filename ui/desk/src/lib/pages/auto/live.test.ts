import { describe, expect, it } from 'vitest';
import { approvalOf, blockedPrerequisites, liveAccountsPath, parseLiveAccountsModel } from './live';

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
  it('주소', () => {
    expect(liveAccountsPath()).toBe('/api/v1/runtime/live-accounts');
  });
});
