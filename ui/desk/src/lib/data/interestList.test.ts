/**
 * `ui.interest_list.v1` 가드 — 서버 `interest_list.rs` 의 답 모양(손으로 쓴 견본 — 생산자 골든
 * `tests/fixtures/runtime/golden/interest_list.json`(`golden_interest_list`)은 다음 생성 회차에 생긴다).
 */
import { describe, expect, it } from 'vitest';
import { ContractError } from './guard';
import { listed, marketItems, movedOrder, parseInterestList } from './interestList';
import { contentFromDrawerKey, drawerKey } from '../shell/overlay.svelte';

const envelope = (data: Record<string, unknown>) => ({
  schema: 'ui.interest_list.v1',
  snapshot_id: 'f1a0c3e5b7d92a02',
  generated_at: '2026-10-18T04:00:00.000000Z',
  source: { kind: 'LEGACY_IMPORT', files: [{ name: 'desk_interest', path: 'data/state/desk_interest.sqlite', mtime: null, status: 'OK', blank_reason: null }] },
  data,
});

const item = (market: string, symbol: string, rank: number, extra: Record<string, unknown> = {}) => ({
  market,
  symbol,
  name: null,
  name_blank_reason: '종목 사전에 없음',
  rank,
  note: null,
  note_blank_reason: { code: 'NOT_APPLICABLE', text: '메모 없음' },
  actor: 'S-1-5-21-0-0-0-1001',
  added_at: '2026-10-18T03:00:00.000000Z',
  changed_at: '2026-10-18T03:30:00.000000Z',
  row_defects: 0,
  ...extra,
});

const base = () => ({
  csrf_token: 'token-1',
  ledger: { status: 'OK', blank_reason: null },
  items: [
    item('KR', '035720', 1),
    {
      market: 'KR',
      symbol: '000660',
      name: 'SK하이닉스',
      rank: 2,
      note: 'HBM 공급',
      actor: 'S-1-5-21-0-0-0-1001',
      added_at: '2026-10-18T03:10:00.000000Z',
      changed_at: '2026-10-18T03:40:00.000000Z',
      row_defects: 0,
    },
    item('US', 'MSFT', 1, {
      added_at: null,
      added_at_blank_reason: { code: 'UNJUDGEABLE', text: '넣은 줄(ADD)을 읽지 못함 — 읽은 고치기 줄로 목록에 둠', input: 'interest_rows', quality: '줄 결함' },
      row_defects: 1,
    }),
  ],
  counts: { KR: 2, US: 1 },
  row_defects: [{ table: 'interest_rows', key: '4', reason: 'action 이 ADD · REMOVE · SET 이 아님' }],
  answer: 'REORDERED',
  answer_blank_reason: null,
  limits: { active_max: 200, retain_days: 90, row_cap: 20000, note_max_chars: 200, rate_max: 30, rate_window_ms: 60000 },
});

describe('ui.interest_list.v1 가드', () => {
  it('두 시장 목록 · 서버 순서 · 메모 · 읽지 못한 줄 · 토큰', () => {
    const d = parseInterestList(envelope(base())).data;
    expect(d.csrf_token).toBe('token-1');
    expect(marketItems(d, 'KR').map((i) => [i.symbol, i.rank])).toEqual([
      ['035720', 1],
      ['000660', 2],
    ]);
    expect(marketItems(d, 'KR')[1]).toMatchObject({ name: 'SK하이닉스', note: 'HBM 공급' });
    const msft = marketItems(d, 'US')[0];
    expect(msft.added_at).toBeNull();
    expect(msft.added_at_blank_reason).toContain('읽지 못함');
    expect(msft.row_defects).toBe(1);
    expect(d.row_defects).toHaveLength(1);
    expect(d.answer).toBe('REORDERED');
    expect(listed(d, 'KR', '000660')).toBe(true);
    expect(listed(d, 'KR', '005930')).toBe(false);
  });

  it('기록을 읽지 못하면 목록이 비고 그 사유를 싣는다 — 있는지 모름(null), "없음" 이 아님', () => {
    const unread = { ...base(), ledger: { status: 'UNREADABLE', blank_reason: '관심 목록 기록을 열지 못함' }, items: [], counts: { KR: 0, US: 0 }, answer: null };
    const d = parseInterestList(envelope(unread)).data;
    expect(d.ledger.blank_reason).toContain('열지 못함');
    expect(listed(d, 'KR', '000660')).toBeNull();
    expect(listed(null, 'KR', '000660')).toBeNull();
  });

  it('수집기 사본의 마지막 쓰기 — 서버 상태 · 문장 그대로, 아직 안 씀은 null + 사유, 그 전 서버는 null(G2-T3 M4)', () => {
    expect(parseInterestList(envelope(base())).data.collector_copy).toBeNull();
    const failed = { ...base(), collector_copy: { status: 'FAILED', at: '2026-10-19T01:00:00.000000Z', text: '수집기 사본을 쓰지 못함 — 수집기는 마지막으로 읽은 목록을 씀', reason: 'state: 접근 거부' } };
    const d = parseInterestList(envelope(failed)).data;
    expect(d.collector_copy?.status).toBe('FAILED');
    expect(d.collector_copy?.reason).toContain('접근 거부');
    const never = parseInterestList(envelope({ ...base(), collector_copy: null, collector_copy_blank_reason: '이 서버가 아직 수집기 사본을 쓰지 않음' })).data;
    expect(never.collector_copy).toBeNull();
    expect(never.collector_copy_blank_reason).toContain('아직');
  });

  it('모르는 상태 · 답 · 시장, 1 아래 순서는 계약 불일치', () => {
    expect(() => parseInterestList(envelope({ ...base(), ledger: { status: 'HIDDEN', blank_reason: null } }))).toThrow(ContractError);
    expect(() => parseInterestList(envelope({ ...base(), answer: 'MUTED' }))).toThrow(ContractError);
    expect(() => parseInterestList(envelope({ ...base(), items: [item('JP', '7203', 1)] }))).toThrow(ContractError);
    expect(() => parseInterestList(envelope({ ...base(), items: [item('KR', '005930', 0)] }))).toThrow(ContractError);
  });

  it('순서 옮기기 = 그 시장 전체 새 순서, 끝 너머는 보낼 것 없음', () => {
    const kr = marketItems(parseInterestList(envelope(base())).data, 'KR');
    expect(movedOrder(kr, '000660', -1)).toEqual(['000660', '035720']);
    expect(movedOrder(kr, '035720', 1)).toEqual(['000660', '035720']);
    expect(movedOrder(kr, '035720', -1)).toBeNull();
    expect(movedOrder(kr, '005930', 1)).toBeNull();
  });

  it('관심 목록 드로어 주소 키 — 연 종목 있음 · 없음, 모르는 시장은 null', () => {
    for (const content of [
      { type: 'interest' as const, market: 'KR' as const, symbol: '000660' },
      { type: 'interest' as const, market: null, symbol: null },
    ]) {
      const key = drawerKey(content);
      expect(key).not.toBeNull();
      expect(contentFromDrawerKey(key as string)).toEqual(content);
    }
    expect(contentFromDrawerKey('interest:JP:7203')).toBeNull();
  });
});
