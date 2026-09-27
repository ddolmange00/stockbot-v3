/**
 * 세션 리포트 사실의 목적형 읽기 — 실데이터 모양(2026-09-23 장중 리포트)에서 화면이 쓰는 필드만, 없는 값은 0 이 아니라 빠짐.
 */
import { describe, expect, it } from 'vitest';
import { breadthBoards, breadthProvenance, breadthTrend, liveIndices, reasonText, watchChanges } from './reportFacts';

const board = (advances: number | null, declines: number | null) => ({
  advances,
  declines,
  unchanged: 84,
  new_high_count: 2,
  new_low_count: 16,
  high_low_window: 252,
  above_ma20_pct: 29.463,
  session: '20260922',
  blank_reasons: [],
});

const marketContext = {
  computed_at_utc: '2026-09-23T06:30:31.042521+00:00',
  breadth_internals: {
    boards: { KOSDAQ: board(533, 802), KOSPI: board(326, 391), KONEX: board(null, 3) },
    effective_anchor: '20260922',
    requested_anchor: '20260923',
    source: 'LOCAL_CACHE',
    stale: true,
    measurement_contract: { basis: 'NEXT_OPEN_TO_CLOSE', horizon_days: 1, min_abs_t: 2.0, min_observations: 250 },
    symbols_scanned: 2714,
  },
};

describe('시장 폭', () => {
  it('보드별 상승·하락 — KOSPI 먼저, 수가 없는 보드는 뺀다(0 막대 금지)', () => {
    const rows = breadthBoards(marketContext);
    expect(rows?.map((r) => r.board)).toEqual(['KOSPI', 'KOSDAQ']);
    expect(rows?.[0]).toMatchObject({ advances: 326, declines: 391, unchanged: 84, newHighs: 2, newLows: 16, session: '20260922' });
    expect(breadthBoards({})).toBeNull();
  });

  it('출처 한 줄은 사람 말 · 기준일이 요청과 다르면 따로 알린다', () => {
    const p = breadthProvenance(marketContext, Date.parse('2026-09-27T00:00:00Z'));
    expect(p?.line).toContain('원천 로컬 캐시');
    expect(p?.line).toContain('최소 250관측');
    expect(p?.line).not.toContain('spearman');
    expect(p?.stale).toBe('요청 기준일 09.23 대신 09.22 값(로컬 캐시)');
  });

  it('추세는 리포트 날짜까지만(뒤 값을 과거 리포트에 섞지 않음)', () => {
    const series = {
      kr_breadth_kospi_adv_close: { points: [['2026-09-22T00:00:00.000000Z', 300], ['2026-09-23T00:00:00.000000Z', 311], ['2026-09-24T00:00:00.000000Z', 700]] as [string, number][] },
      kr_breadth_kospi_dec_close: { points: [['2026-09-23T00:00:00.000000Z', 548]] as [string, number][] },
    };
    const lines = breadthTrend(series, '2026-09-23');
    expect(lines?.[0].points).toEqual([
      { x: '2026-09-22', y: 300 },
      { x: '2026-09-23', y: 311 },
    ]);
    expect(lines?.[1].points).toEqual([{ x: '2026-09-23', y: 548 }]);
    expect(breadthTrend({}, '2026-09-23')).toBeNull();
  });
});

describe('실시간 지수 · 변동 사유', () => {
  it('지수 = 흔한 이름 · 현재값 · 등락, 원 이름·코드는 툴팁, 의심은 사유', () => {
    const v = liveIndices({
      fetched_at_utc: '2026-09-23T06:31:31.522512+00:00',
      rows: [{ change: 61.02, change_pct: 0.87, code: '0001', current: 7078.93, name: '종합', suspect: true, suspect_reason: '전일 대비 급변' }],
      source: 'kis',
    });
    expect(v?.rows[0]).toMatchObject({ name: 'KOSPI', raw: '종합 · 코드 0001', current: 7078.93, suspect: '전일 대비 급변' });
    expect(liveIndices({ rows: 'x' })).toBeNull();
  });

  it('사유 코드는 화면 말 — 모르는 것은 원문', () => {
    expect(reasonText('stale:7d')).toBe('7일 갱신 없음');
    expect(reasonText('maturation:MTF_ALIGNED,POCKET_PIVOT_DETECTED')).toBe('신호 성숙 · 다중시간프레임 정렬, 포켓 피벗');
    expect(reasonText('pinned scenario valid_until elapsed')).toBe('고정 시나리오 유효 기한 지남');
    expect(reasonText('new producer sentence')).toBe('new producer sentence');
    expect(reasonText(null)).toBe('—');
  });

  it('관심종목 변동의 식별자는 글자가 아니라 툴팁 묶음으로', () => {
    const rows = watchChanges([
      {
        effective_date: '2026-09-23',
        event_id: 'watchlist:079940:REMOVED:2026-09-23',
        event_type: 'REMOVED',
        reason: 'stale:7d',
        registration_provenance: { candidate_id: '2478aaec108d:079940', feature_revision: 'git:4e3d106e' },
        scan_strategy: 'SWING_BREAKOUT',
        symbol: '079940',
      },
    ]);
    expect(rows?.[0]).toMatchObject({ date: '2026-09-23', symbol: '079940', event: 'REMOVED', strategy: 'SWING_BREAKOUT' });
    expect(rows?.[0].ids).toBe('사건 watchlist:079940:REMOVED:2026-09-23 · 후보 2478aaec108d:079940 · 특징 git:4e3d106e');
  });
});
