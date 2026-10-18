/**
 * `ui.alert_mutes.v1` 가드 — 서버 `alert_mute.rs` 의 답 모양(손으로 쓴 견본): 꺼 둔 알림 한 건 · 기록 상태 · 한계 · 토큰.
 */
import { describe, expect, it } from 'vitest';
import { ContractError } from './guard';
import { mutable, parseAlertMutes } from './alertMutes';

const envelope = (data: Record<string, unknown>) => ({
  schema: 'ui.alert_mutes.v1',
  snapshot_id: 'f1a0c3e5b7d92a01',
  generated_at: '2026-10-18T04:00:00.000000Z',
  source: { kind: 'LEGACY_IMPORT', files: [{ name: 'desk_alert_mutes', path: 'data/state/desk_alert_mutes.sqlite', mtime: null, status: 'OK', blank_reason: null }] },
  data,
});

const base = () => ({
  csrf_token: 'token-1',
  ledger: { status: 'OK', blank_reason: null },
  mutes: [
    {
      market: 'KR',
      symbol: '000660',
      name: 'SK하이닉스',
      tier: 4,
      actor: 'S-1-5-21-0-0-0-1001',
      at: '2026-10-18T03:59:00.000000Z',
      note: null,
      note_blank_reason: { code: 'NOT_APPLICABLE', text: '메모 없이 끔' },
    },
  ],
  row_defects: [],
  answer: 'MUTED',
  answer_blank_reason: null,
  limits: { tiers: [3, 4], retain_days: 90, row_cap: 5000, active_max: 1000, note_max_chars: 200, rate_max: 30, rate_window_ms: 60000 },
});

describe('ui.alert_mutes.v1 가드', () => {
  it('꺼 둔 알림 · 기록 상태 · 토큰 · 끌 수 있는 단계(서버 limits)', () => {
    const d = parseAlertMutes(envelope(base())).data;
    expect(d.csrf_token).toBe('token-1');
    expect(d.mutes).toHaveLength(1);
    expect(d.mutes[0]).toMatchObject({ market: 'KR', symbol: '000660', tier: 4, note: null });
    expect(d.answer).toBe('MUTED');
    expect(mutable(4, d.limits)).toBe(true);
    expect(mutable(2, d.limits)).toBe(false);
    expect(mutable(1, null)).toBe(false);
  });

  it('기록을 읽지 못하면 목록이 비고 그 사유를 싣는다 — 모르는 상태 · 답은 계약 불일치', () => {
    const unread = { ...base(), ledger: { status: 'UNREADABLE', blank_reason: '알림 끄기 기록을 열지 못함' }, mutes: [], answer: null };
    expect(parseAlertMutes(envelope(unread)).data.ledger.blank_reason).toContain('열지 못함');
    expect(() => parseAlertMutes(envelope({ ...base(), ledger: { status: 'HIDDEN', blank_reason: null } }))).toThrow(ContractError);
    expect(() => parseAlertMutes(envelope({ ...base(), answer: 'DONE' }))).toThrow(ContractError);
  });
});
