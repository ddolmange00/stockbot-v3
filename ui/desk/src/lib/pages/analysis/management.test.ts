/**
 * 보유 로트 관리 칸(FLOW-1018 §1-7 '프로필') — 서버 `management` 파서와 줄 말. 서버 값 · 용어집 말만, 옛 서버(칸 없음)와 사유는 그대로.
 */
import { describe, expect, it } from 'vitest';
import { ContractError } from '../../data/guard';
import { parseManagement } from '../../data/runtime';
import { bandWhyText, managementLines } from './management';

const SERVER = {
  profile: { profile: 'DAY', family: 'BREAKOUT', grade: 'B', story_ppm: 512_000, story_session: '2026-10-16', source: 'FIRST_BAR', set_at: '2026-10-16T01:10:00.000000Z' },
  band: {
    watch: { lo: '71250', hi: '72000', strength_milli: 850, id: 'res2', tf: 'M15', touched_end: '2026-10-16T02:15:00.000000Z', judged: 2 },
    last: { verdict: 'UNCLEAR', tf: 'M15', basis: 'TOD_RVOL', why: 'CVD_NOT_SUBSCRIBED', bar_end: '2026-10-16T02:30:00.000000Z', close: '71900', lo: '71250', hi: '72000', volume: 1200, volume_mean: 900 },
    passed: ['70000'],
  },
  day_surge: null,
  day_surge_blank_reason: { code: 'NOT_APPLICABLE', text: '급등 기록 없음' },
  day_climax: null,
  day_climax_blank_reason: { code: 'NOT_APPLICABLE', text: '장중 과열 봉 기록 없음' },
  rebuy: null,
  rebuy_blank_reason: { code: 'NOT_APPLICABLE', text: '재매수 대기 없음' },
};

describe('관리 칸', () => {
  it('서버 값 그대로 — 러너가 기록하지 않은 칸은 없음(false · null), 옛 서버는 null', () => {
    expect(parseManagement(undefined, 'm')).toBeNull();
    // 사유 객체는 봉투 해석(parseEnvelope)이 문장으로 바꾼 뒤 — 여기서는 문장으로 넣는다.
    const m = parseManagement({ ...SERVER, day_surge_blank_reason: '급등 기록 없음', day_climax_blank_reason: '과열 없음', rebuy_blank_reason: '재매수 없음' }, 'm');
    expect(m?.profile?.undecided).toBe(false);
    expect(m?.band?.watch?.judged).toBe(2);
    expect(m?.band?.last?.basis).toBe('TOD_RVOL');
    expect(m?.band?.reject_due).toBe(false);
    expect(m?.band?.passed).toEqual(['70000']);
    expect(m?.day_surge).toBeNull();
    expect(m?.day_surge_blank_reason).toBe('급등 기록 없음');
  });

  it('모르는 판정 어휘는 계약 위반', () => {
    const bad = structuredClone(SERVER);
    bad.band.last.verdict = 'MAYBE';
    expect(() => parseManagement({ ...bad, day_surge_blank_reason: null, day_climax_blank_reason: null, rebuy_blank_reason: null }, 'm')).toThrow(ContractError);
  });

  it('줄 — 프로필 · 계열 · 등급, 지켜보는 띠와 마지막 판정 · 확인, 없는 부분은 넣지 않음', () => {
    const m = parseManagement({ ...SERVER, day_surge_blank_reason: null, day_climax_blank_reason: null, rebuy_blank_reason: null }, 'm');
    if (!m) throw new Error('management');
    const lines = managementLines(m);
    expect(lines.map((l) => l.label)).toEqual(['관리 프로필', '강한 저항대']);
    expect(lines[0].text).toBe('단타 · 돌파 · 등급 B');
    expect(lines[0].tip).toContain('스토리 점수 51.2%');
    expect(lines[1].text).toContain('지켜보는 띠 71,250–72,000(15분봉 · 강도 0.85 · 판단 봉 2)');
    expect(lines[1].text).toContain('마지막 판정 애매 · 15분봉 종가 71,900 · 확인 = 거래량(그 시간대 기대 대비) 1,200 / 기준 900');
    expect(lines[1].tip).toContain('CVD 로 확인하지 못한 까닭: 이 종목의 체결 흐름을 구독하지 않음');
    expect(lines[1].tip).toContain('돌파한 띠 1개');
  });

  it('미정 · 등급 없음은 그 사실과 원인, 프로필이 없으면 서버 사유', () => {
    const m = parseManagement(
      { profile: { profile: 'SWING', family: 'PULLBACK', grade_cause: 'STORY_COVERAGE_LOW', source: 'FIRST_BAR', set_at: null, undecided: true }, band: null, band_blank_reason: '닿은 띠 없음', day_surge: null, day_climax: null, rebuy: null },
      'm',
    );
    if (!m) throw new Error('management');
    const [profile, band] = managementLines(m);
    expect(profile.text).toBe('미정 — 스윙 규칙으로 관리(첫 등급이 한 번 정함) · 눌림 · 등급 없음(스토리 항목을 아는 비율이 낮아 등급을 매기지 않음)');
    expect(band).toEqual({ label: '강한 저항대', text: '닿은 띠 없음', tip: null, blank: true });
  });

  it('CVD 못 쓴 까닭 — 쉼표로 이은 코드와 원문 꼬리', () => {
    expect(bandWhyText('CVD_FLOW_UNREADABLE:disk,CVD_SIDE_MIXED')).toBe('체결 흐름을 읽지 못함(disk) · 그 봉 안에 근사 방향 분이 섞임');
    expect(bandWhyText('CVD_NEW_CAUSE')).toBe('CVD_NEW_CAUSE');
  });
});
