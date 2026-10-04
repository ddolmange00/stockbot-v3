/**
 * 러너 섹터 단면(세대 17)의 글자 — 서버 값을 그대로 쓰고 기준 세션·계산 시각을 값 옆에 붙이는지, 없으면 서버 이유를 그대로
 * 쓰는지, 옛 응답(used·text 만)을 러너 값으로 읽지 않는지 본다.
 */
import { describe, expect, it } from 'vitest';
import { parseRsRunner, parseRsRunnerMember } from '../../data/atlas';
import { bandText, memberText, rsText, sectionHead } from './runnerView';

const SECTION = {
  used: true,
  status: 'READY',
  blank_reason: null,
  text: '러너 섹터 단면 — 러너 등급(§3-3)이 읽는 그대로',
  market: 'KR',
  section: 'BUILT',
  basis: 'BENCHMARK_SESSION',
  why: null,
  as_of: '2026-09-25',
  computed_at: '2026-09-25T07:30:00.000000Z',
  published_at: '2026-09-25T07:31:00.000000Z',
  horizon_sessions: 21,
  universe: 8,
  with_bar: 7,
  members: 6,
  left_out: 1,
  sectors: [
    { sector: '전기·전자', rank: 1, n_sectors: 2, rs_pct: 2.13, pctile: 100, is_leading: true, is_lagging: false, member_count: 3, cap_weighted_return_pct: 6.9, market_return_pct: 4.77 },
    { sector: '운송장비', rank: 2, n_sectors: 2, rs_pct: -5.4, pctile: 0, is_leading: false, is_lagging: true, member_count: 3, cap_weighted_return_pct: -0.63, market_return_pct: 4.77 },
  ],
};

const MEMBER = {
  used: true,
  status: 'READY',
  blank_reason: null,
  text: '러너 섹터 단면 — 러너 등급(§3-3)이 읽는 그대로',
  sector: '전기·전자',
  reading: { state: 'RATED', rank: 1, n_sectors: 2, rs_pct: 2.13, pctile: 100, is_leading: true, is_lagging: false, member_count: 3 },
  as_of: '2026-09-25',
  computed_at: '2026-09-25T07:30:00.000000Z',
  published_at: '2026-09-25T07:31:00.000000Z',
};

describe('러너 섹터 단면 — 서버 값 그대로, 기준 시점과 함께', () => {
  it('머리 줄은 기준 세션·계산 시각·크기, 순위 줄은 서버 RS 와 띠', () => {
    const block = parseRsRunner(SECTION, 'section');
    if (!block) throw new Error('section');
    expect(sectionHead(block)).toBe('국장 러너 섹터 단면 — 기준 세션 2026-09-25 · 계산 09.25 16:30 · 기준 = 벤치마크 최신 일봉 · 구성 6 / 기준 세션 일봉 7 / 유니버스 8');
    expect(block.sectors.map((r) => [r.rank, rsText(r.rs_pct), bandText(r)])).toEqual([
      [1, '+2.1%p', '선도'],
      [2, '−5.4%p', '후행'],
    ]);
  });

  it('만들지 못한 단면은 러너의 이유, 게시가 없으면 서버 이유', () => {
    const noMap = parseRsRunner({ ...SECTION, section: 'NO_MAP', basis: 'GRADE_LAST_HELD', why: '섹터 소속 스냅샷 없음', members: 0, left_out: 0, sectors: [] }, 'noMap');
    if (!noMap) throw new Error('noMap');
    expect(sectionHead(noMap)).toBe('국장 러너 섹터 단면 — 만들지 못함: 섹터 소속 스냅샷 없음 (기준 세션 2026-09-25 · 계산 09.25 16:30 · 기준 = 등급이 마지막으로 읽은 단면)');
    const absent = parseRsRunner(
      { ...SECTION, used: false, status: 'NOT_READY', blank_reason: 'runtime.sqlite 없음', section: null, basis: null, as_of: null, computed_at: null, published_at: null, horizon_sessions: null, universe: null, with_bar: null, members: null, left_out: null, sectors: [] },
      'absent',
    );
    if (!absent) throw new Error('absent');
    expect(sectionHead(absent)).toBe('국장 러너 섹터 단면 — 없음: runtime.sqlite 없음');
  });

  it('옛 응답(used·text 만)은 러너 값으로 읽지 않는다', () => {
    expect(parseRsRunner({ used: false, text: '러너 미사용 — 데스크 관측' }, 'old')).toBeNull();
    expect(parseRsRunnerMember({ used: false, text: '러너 미사용 — 데스크 관측' }, 'old')).toBeNull();
  });

  it('종목 줄 — 순위·RS·백분위·띠, 순위가 없으면 그 이유', () => {
    const rated = parseRsRunnerMember(MEMBER, 'member');
    if (!rated) throw new Error('member');
    expect(memberText(rated)).toBe('러너 섹터 전기·전자 — 1/2위 · RS +2.1%p · 백분위 100 · 선도 (기준 세션 2026-09-25 · 계산 09.25 16:30)');
    const unranked = parseRsRunnerMember({ ...MEMBER, reading: { state: 'UNRANKED', why: '시총 없음' } }, 'unranked');
    if (!unranked) throw new Error('unranked');
    expect(memberText(unranked)).toBe('러너 섹터 전기·전자 — 순위 없음: 시총 없음 (기준 세션 2026-09-25 · 계산 09.25 16:30)');
    const outside = parseRsRunnerMember({ ...MEMBER, sector: null, reading: null, blank_reason: '이 종목은 러너 섹터 단면에 없음' }, 'outside');
    if (!outside) throw new Error('outside');
    expect(memberText(outside)).toBe('러너 섹터 — 이 종목은 러너 섹터 단면에 없음 (기준 세션 2026-09-25 · 계산 09.25 16:30)');
  });
});
