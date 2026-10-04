/**
 * 러너 지지 존(세대 17) 상자 — 서버 `structure_zone` 그대로 기준 세션 봉부터 그리고, 존이 없거나 준비되지 않았으면 그리지
 * 않는다(0 이나 빈 상자로 채우지 않음).
 */
import { describe, expect, it } from 'vitest';
import type { Bar, StructureZone } from '../../data/instrument';
import { runnerZoneBox } from './planView';

const BARS = ['2023-11-13', '2023-11-14', '2023-11-15'].map((date) => ({ date }) as unknown as Bar);

const ZONE: StructureZone = {
  status: 'READY',
  blank_reason: null,
  text: '러너 지지 존',
  instrument_id: '005930',
  anchor: '71500',
  has_zone: true,
  lo: '69000',
  hi: '70000',
  role: 'SUPPORT',
  as_of_date: '2023-11-14',
  occurred_at: '2023-11-14T13:13:20.000000Z',
  available_at: '2023-11-14T13:13:20.000000Z',
  published_at: '2023-11-14T13:14:20.000000Z',
  quality: 'HEALTHY',
  revision: 0,
};

describe('러너 지지 존 상자', () => {
  it('기준 세션 봉부터, 러너 톤으로', () => {
    expect(runnerZoneBox(ZONE, BARS)).toEqual([{ key: 'runner-zone', lo: 69000, hi: 70000, from: 1, label: '러너 지지 존', tone: 'runner' }]);
  });

  it('기준 세션이 보이는 봉보다 뒤면 마지막 봉부터', () => {
    expect(runnerZoneBox({ ...ZONE, as_of_date: '2023-11-20' }, BARS)[0]?.from).toBe(2);
  });

  it('존이 없거나 준비되지 않았으면 상자 없음', () => {
    expect(runnerZoneBox({ ...ZONE, has_zone: false, lo: null, hi: null }, BARS)).toEqual([]);
    expect(runnerZoneBox({ ...ZONE, status: 'NOT_READY' }, BARS)).toEqual([]);
    expect(runnerZoneBox(null, BARS)).toEqual([]);
    expect(runnerZoneBox(ZONE, [])).toEqual([]);
  });
});
