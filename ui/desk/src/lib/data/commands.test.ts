/**
 * §22 운영 명령 계약 가드 — Rust 생산자 골든(`rust/stock-host/tests/fixtures/commands/golden/*.json`, surface_command.rs 가
 * 실제 러너 상태 폴더 위에서 만든 `data`·`files`)을 §14 봉투에 싸서 가드에 통과시킨다. 손으로 쓴 JSON 없음.
 */
import { describe, expect, it } from 'vitest';
import notRunning from '../../../../../rust/stock-host/tests/fixtures/commands/golden/human_command_not_running.json';
import ready from '../../../../../rust/stock-host/tests/fixtures/commands/golden/human_command_ready.json';
import stale from '../../../../../rust/stock-host/tests/fixtures/commands/golden/human_command_receipt_stale.json';
import killed from '../../../../../rust/stock-host/tests/fixtures/commands/golden/human_command_killed.json';
import killRelease from '../../../../../rust/stock-host/tests/fixtures/commands/golden/human_command_receipt_kill_release.json';
import resume from '../../../../../rust/stock-host/tests/fixtures/commands/golden/human_command_receipt_resume.json';
import unreadable from '../../../../../rust/stock-host/tests/fixtures/commands/golden/human_command_unreadable.json';
import unknownReceipt from '../../../../../rust/stock-host/tests/fixtures/commands/golden/human_command_receipt_unknown.json';
import autoKr from '../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_auto_kr.json';
import autoKrUnreadable from '../../../../../rust/stock-host/tests/fixtures/commands/golden/runtime_auto_kr_unreadable.json';
import { controlLine } from '../pages/auto/view';
import { parseRuntimeAuto } from './runtime';
import { COMMAND_SCHEMA, defaultOrderAccount, innerCause, isTakeProfitIntent, newCommandId, orderAccountsOf, orderEndedOf, parseCommands, parseReceipt, scopeOf, type CommandsData } from './commands';

/** 그 시장의 모의 계좌 줄(주문 계좌 — 자동매매 스위치가 여기 있다). */
function paper(data: CommandsData, market: 'KR' | 'US') {
  return orderAccountsOf(data, market, 'PAPER')[0] ?? null;
}

const SWITCH = ['PAUSE_NEW_RISK', 'RESUME_NEW_RISK', 'KILL_RELEASE', 'REQUEST_RECONCILE'];

function envelope(schema: string, golden: { data: unknown; files: unknown }): unknown {
  return {
    schema,
    snapshot_id: '0123456789abcdef',
    generated_at: '2026-09-26T00:00:00Z',
    source: { kind: 'RUNTIME', files: golden.files },
    data: golden.data,
  };
}

describe('ui.human_command.v1', () => {
  it('러너가 허용하는 것 · 이유 · revision 을 서버 값 그대로 읽는다(계좌 명령은 주문 계좌 줄, 범위는 플랫폼 하나)', () => {
    const env = parseCommands(envelope(COMMAND_SCHEMA.availability, ready));
    const kr = paper(env.data, 'KR');
    const us = paper(env.data, 'US');
    const platform = scopeOf(env.data, 'PLATFORM');
    expect(env.data.scopes.map((s) => s.scope)).toEqual(['PLATFORM']);
    expect(kr).toMatchObject({ lane: 'PAPER', venue: 'KIS_PAPER', account_id: 'KR-PAPER-1', revision: 0 });
    expect(kr?.commands.slice(0, 4).map((c) => c.kind)).toEqual(SWITCH);
    // 데스크는 킬을 걸지 않는다 — 킬 켜기 줄이 없다.
    expect(kr?.commands.some((c) => c.kind === 'KILL_ACTIVATE')).toBe(false);
    expect(kr?.commands.find((c) => c.kind === 'PAUSE_NEW_RISK')?.allowed).toBe(true);
    expect(kr?.commands.find((c) => c.kind === 'KILL_RELEASE')).toMatchObject({ allowed: false, risk_class: 'RISK_INCREASING' });
    // 재개(스위치의 ON)는 일시정지가 없어도 열린다 — 하루 손실 한도 정지를 받아들이는 길.
    expect(kr?.commands.find((c) => c.kind === 'RESUME_NEW_RISK')).toMatchObject({ allowed: true, risk_class: 'RISK_INCREASING' });
    // 러너 human pipe 가 두 시장 계좌를 다 받는다 — 미장도 같은 깊이.
    expect(env.data.pipe?.accounts).toEqual(['KR-PAPER-1', 'US-PAPER-1']);
    expect(us?.revision).toBe(0);
    expect(us?.commands.find((c) => c.kind === 'PAUSE_NEW_RISK')?.allowed).toBe(true);
    expect(defaultOrderAccount(env.data.order_accounts, 'US')?.account_id).toBe('US-PAPER-1');
    expect(platform?.commands.map((c) => [c.kind, c.allowed])).toEqual([
      ['DRAIN', true],
      ['STOP', true],
    ]);
    expect(env.data.csrf_token).toBe('<token>');
  });

  it('러너가 멈춘 것으로 보여도 브레이크는 열려 있고(주의 문장만), 종료는 감독기가 없으면 NOT_RUNNING', () => {
    const env = parseCommands(envelope(COMMAND_SCHEMA.availability, notRunning));
    expect(env.data.platform?.runtime_alive).toBe(false);
    const kr = paper(env.data, 'KR');
    for (const kind of ['PAUSE_NEW_RISK', 'REQUEST_RECONCILE']) {
      const row = kr?.commands.find((c) => c.kind === kind);
      expect(row?.allowed).toBe(true);
      expect(row?.notice).toContain('표면 판정');
    }
    expect(kr?.commands.find((c) => c.kind === 'RESUME_NEW_RISK')?.block).toBe('NOT_RUNNING');
    expect(scopeOf(env.data, 'PLATFORM')?.commands.every((c) => c.block === 'NOT_RUNNING' && c.blank_reason)).toBe(true);
    expect(env.data.reason_log?.status).toBe('MISSING');
  });

  it('킬이 켜진 동안: 킬 해제만 열리고(일시정지는 남는다는 서버 문장), 재개는 킬 해제 뒤', () => {
    const env = parseCommands(envelope(COMMAND_SCHEMA.availability, killed));
    const kr = paper(env.data, 'KR');
    expect(kr?.revision).toBe(1);
    expect(kr?.control).toMatchObject({ kill_engaged: true, paused: true });
    const release = kr?.commands.find((c) => c.kind === 'KILL_RELEASE');
    expect(release?.allowed).toBe(true);
    expect(release?.notice).toContain('일시정지는 남는다');
    expect(kr?.commands.find((c) => c.kind === 'RESUME_NEW_RISK')).toMatchObject({ allowed: false, block: 'NOT_ALLOWED' });
  });

  it('다른 schema 는 계약 불일치', () => {
    expect(() => parseCommands(envelope(COMMAND_SCHEMA.receipt, ready))).toThrow();
  });
});

describe('ui.human_command_receipt.v1', () => {
  it('바뀐 revision 을 보호 명령으로 통과시킨 기록을 싣는다', () => {
    const env = parseReceipt(envelope(COMMAND_SCHEMA.receipt, stale));
    expect(env.data.phase).toBe('APPLIED');
    expect(env.data.settled).toBe(true);
    expect(env.data.ledger?.intake).toBe('ACCEPTED_STALE');
    expect(env.data.ledger?.stale_observed.map((s) => [s.stage, s.expected_revision, s.current_revision])).toEqual([
      ['INTAKE', 7, 0],
      ['DISPATCH', 7, 0],
    ]);
    expect(env.data.reason).toBe('화면이 낡았어도 멈춘다');
  });

  it('수동 해제·재개는 화면의 revision 그대로 접수되고 적용된다(바뀐 revision 통과 없음)', () => {
    for (const [golden, kind, revision] of [
      [killRelease, 'KILL_RELEASE', 1],
      [resume, 'RESUME_NEW_RISK', 2],
    ] as const) {
      const env = parseReceipt(envelope(COMMAND_SCHEMA.receipt, golden));
      expect(env.data.kind).toBe(kind);
      expect(env.data.phase).toBe('APPLIED');
      expect(env.data.expected_revision).toBe(revision);
      expect(env.data.ledger?.intake).toBe('ACCEPTED');
      expect(env.data.ledger?.stale_observed).toEqual([]);
    }
  });

  it('러너가 사람 주문에 한 일(§9-3 gen 26) — 서버의 reading 과 그 주문을 싣고, 칸이 없는 옛 응답은 null', () => {
    const data = {
      ...(stale.data as Record<string, unknown>),
      handoff: {
        resolution: 'ISSUED',
        code: 'MODIFY_REPLACED',
        cause: 'i-replace',
        resolved_at: '2026-10-15T00:00:00.000000Z',
        reading: 'ORDER_GONE',
        order: {
          intent_id: 'i-replace',
          side: 'BUY',
          kind: 'LIMIT',
          limit_price: '72000',
          ceiling: false,
          qty: '10',
          filled: '0',
          remaining: '10',
          state: 'REJECTED',
          refusal: 'LIVE_OFF',
        },
      },
    };
    const env = parseReceipt(envelope(COMMAND_SCHEMA.receipt, { data, files: stale.files }));
    expect(env.data.handoff?.reading).toBe('ORDER_GONE');
    expect(env.data.handoff?.order?.refusal).toBe('LIVE_OFF');
    expect(parseReceipt(envelope(COMMAND_SCHEMA.receipt, stale)).data.handoff).toBeNull();
    const odd = { ...data, handoff: { ...data.handoff, reading: 'MAYBE' } };
    expect(() => parseReceipt(envelope(COMMAND_SCHEMA.receipt, { data: odd, files: stale.files }))).toThrow();
  });
});

describe('러너가 판독하지 못하는 제어 기록(감사 2 #3)', () => {
  it('명령 모델: 상태 UNREADABLE · 값·revision 은 null · 모든 계좌 명령이 사유와 함께 꺼짐', () => {
    const env = parseCommands(envelope(COMMAND_SCHEMA.availability, unreadable));
    const kr = paper(env.data, 'KR');
    expect(kr?.control).toMatchObject({ state: 'UNREADABLE', kill_engaged: null, paused: null });
    expect(kr?.revision).toBeNull();
    expect(kr?.commands.filter((c) => c.allowed)).toEqual([]);
  });

  it('자동매매 Z1: 판독 불가는 "열림"이 아니라 차단으로 그린다(서버 state 그대로)', () => {
    // The Rust golden redacts the run's wall-clock trading date as `<today>` (surface_command.rs scrub).
    const golden = JSON.parse(JSON.stringify(autoKrUnreadable).replaceAll('"<today>"', '"2026-09-27"'));
    const env = parseRuntimeAuto(envelope('ui.runtime_auto.v1', golden));
    expect(env.data.control?.state).toBe('UNREADABLE');
    expect(env.data.control?.revision).toBeNull();
    expect(controlLine(env.data.control, null).tone).toBe('crit');
    // 러너 원천 골든의 files 에는 mtime 이 없다 — 봉투의 files 는 이 확인과 무관해 비운다.
    const open = parseRuntimeAuto(envelope('ui.runtime_auto.v1', { data: autoKr.data, files: [] }));
    expect(open.data.control?.state).toBe('ABSENT');
  });
});

describe('결과 모름(감사 2 #8)', () => {
  it('표면 재기동 뒤 원장에 행이 없는 명령은 UNKNOWN — 보내지 않았다고 하지 않는다', () => {
    const env = parseReceipt(envelope(COMMAND_SCHEMA.receipt, unknownReceipt));
    expect(env.data.phase).toBe('UNKNOWN');
    expect(env.data.door_error).toBeNull();
    expect(env.data.ledger_blank_reason).toContain('결과 기록 없음');
  });
});

describe('명령 id', () => {
  it('서버 규칙(접두 · 영숫자·-·_ · 64자 이하)을 지킨다', () => {
    const id = newCommandId('desk-', 1_790_000_000_000, () => 0.5);
    expect(id.startsWith('desk-')).toBe(true);
    expect(id.length).toBeGreaterThanOrEqual(13);
    expect(id.length).toBeLessThanOrEqual(64);
    expect(/^[A-Za-z0-9_-]+$/.test(id)).toBe(true);
  });
});

// de 10-15: 취소 · 정정이 아무것도 하지 않은 원인(HUMAN_ORDER_ENDED)과 정정의 새 주문이 기다리는 브레이크.
describe('order ended causes', () => {
  it('reads the cause head only', () => {
    expect(orderEndedOf('FILLED')).toEqual({ kind: 'STATE', state: 'FILLED' });
    expect(orderEndedOf('CANCELLED: the order ended before its cancel went')).toEqual({ kind: 'STATE', state: 'CANCELLED' });
    expect(orderEndedOf('CANCEL_PENDING: desk-abc12345 is cancelling it')).toEqual({ kind: 'PENDING' });
    expect(orderEndedOf('ORDER_UNKNOWN: no intent i-9')).toEqual({ kind: 'UNKNOWN' });
    expect(orderEndedOf('KILL_RESTING_BUY: the system withdraws the order')).toEqual({ kind: 'WITHDRAWN', reason: 'KILL_RESTING_BUY' });
    // execd 의 자체 취소(시스템 관리가 묻지 않은 취소)도 시스템이 거두는 쪽, 사람의 취소 사유는 다른 명령이 진행 중.
    expect(orderEndedOf('CANCEL_IN_FLIGHT: the system withdraws the order')).toEqual({ kind: 'WITHDRAWN', reason: 'CANCEL_IN_FLIGHT' });
    expect(orderEndedOf('HUMAN_CANCEL: desk-abc12345')).toEqual({ kind: 'PENDING' });
  });

  it('takes the inner cause of a nested one', () => {
    expect(innerCause('HUMAN_ORDER_BLOCKED: NEW_RISK_NOT_READY: TRUTH_MISSING: broker truth')).toBe('NEW_RISK_NOT_READY: TRUTH_MISSING: broker truth');
    expect(innerCause('QUOTE_ABSENT')).toBeNull();
  });
});

// de U9: 사람의 익절 주문 id 는 `pm:<로트>:HUMAN_TP:<ns>`.
describe('take-profit intent', () => {
  it('reads the cause segment before the last numeric one', () => {
    expect(isTakeProfitIntent('pm:KR-PAPER-1:lot:CMD-1:HUMAN_TP:1800000000000000000')).toBe(true);
    expect(isTakeProfitIntent('pm:KR-PAPER-1:lot:CMD-1:HUMAN_PROTECT:1800000000000000000')).toBe(false);
    expect(isTakeProfitIntent('buy:CMD-1')).toBe(false);
    expect(isTakeProfitIntent('pm:lot:HUMAN_TP:')).toBe(false);
  });
});
