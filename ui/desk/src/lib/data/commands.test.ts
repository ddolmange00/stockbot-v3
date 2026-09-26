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
import { COMMAND_SCHEMA, newCommandId, parseCommands, parseReceipt, scopeOf } from './commands';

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
  it('러너가 허용하는 것 · 이유 · revision 을 서버 값 그대로 읽는다', () => {
    const env = parseCommands(envelope(COMMAND_SCHEMA.availability, ready));
    const kr = scopeOf(env.data, 'KR');
    const us = scopeOf(env.data, 'US');
    const platform = scopeOf(env.data, 'PLATFORM');
    expect(kr?.revision).toBe(0);
    expect(kr?.commands.map((c) => c.kind)).toEqual(['PAUSE_NEW_RISK', 'RESUME_NEW_RISK', 'KILL_ACTIVATE', 'KILL_RELEASE', 'REQUEST_RECONCILE']);
    expect(kr?.commands.find((c) => c.kind === 'KILL_ACTIVATE')?.allowed).toBe(true);
    expect(kr?.commands.find((c) => c.kind === 'KILL_RELEASE')).toMatchObject({ allowed: false, risk_class: 'RISK_INCREASING' });
    expect(kr?.commands.find((c) => c.kind === 'RESUME_NEW_RISK')).toMatchObject({ allowed: false, risk_class: 'RISK_INCREASING' });
    expect(kr?.commands.every((c) => c.notice === null)).toBe(true);
    expect(kr?.gaps).toEqual([]);
    // 러너 human pipe 가 두 시장 계좌를 다 받는다 — 미장도 같은 깊이.
    expect(env.data.pipe?.accounts).toEqual(['KR-SHADOW-1', 'US-SHADOW-1']);
    expect(us?.revision).toBe(0);
    expect(us?.commands.find((c) => c.kind === 'KILL_ACTIVATE')?.allowed).toBe(true);
    expect(platform?.commands.map((c) => [c.kind, c.allowed])).toEqual([
      ['DRAIN', true],
      ['STOP', true],
    ]);
    expect(env.data.csrf_token).toBe('<token>');
  });

  it('러너가 멈춘 것으로 보여도 브레이크는 열려 있고(주의 문장만), 종료는 감독기가 없으면 NOT_RUNNING', () => {
    const env = parseCommands(envelope(COMMAND_SCHEMA.availability, notRunning));
    expect(env.data.platform?.runtime_alive).toBe(false);
    const kr = scopeOf(env.data, 'KR');
    for (const kind of ['PAUSE_NEW_RISK', 'KILL_ACTIVATE', 'REQUEST_RECONCILE']) {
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
    const kr = scopeOf(env.data, 'KR');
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
