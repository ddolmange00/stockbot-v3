/**
 * 꿀종목 표 부품(정민님 11-03 L-3 — 종목 등급 S 누적) — 거르기는 서버 행을 빼기만, 등급 · S 누적 · 셋업 · 진입 거리 칸은 서버 값 그대로,
 * '셋업 없음'은 서버 `live_setup` 이 false 일 때만.
 * 입력 = 견본(fixtures/honey.ts — 네 상태 · 미장 행)을 골든 봉투에 넣어 가드에 통과시킨 행.
 */
import { describe, expect, it } from 'vitest';
import { NO_REASON } from '../../blank';
import { parseScreener } from '../../data/discover';
import { HONEY_DISCOVER } from '../../fixtures/honey';
import { fixtureTopic } from '../../fixtures/index';
import { groupInOrder } from '../../widgets/phoneList';
import {
  HONEY_GROUP_LABEL,
  HONEY_GROUP_ORDER,
  STATUS_SHORT,
  atrText,
  dateWord,
  entryCell,
  gradeCell,
  honeyGroupOf,
  phoneGroupLine,
  phoneLine,
  rowsOf,
  sCell,
  scoreWord,
  setupCell,
  shareText,
  statusCell,
  strategyWord,
  unitText,
} from './discoverTable';

const screener = () => {
  const env = structuredClone(fixtureTopic('a', 'screener')) as { data: { markets: Record<'KR' | 'US', Record<string, unknown>> } };
  for (const m of ['KR', 'US'] as const) {
    env.data.markets[m].discover = structuredClone(HONEY_DISCOVER[m]);
    env.data.markets[m].discover_blank_reason = null;
  }
  return parseScreener(env).data;
};
const kr = () => screener().markets.KR.discover!.rows;
const us = () => screener().markets.US.discover!.rows;

describe('꿀종목 표', () => {
  it('점수 · 범위는 내림(0.749 를 0.75 로 올려 S 경계를 넘어 보이게 하지 않는다) · 거리는 두 자리', () => {
    expect(unitText(0.749)).toBe('0.74');
    expect(unitText(0.81)).toBe('0.81');
    expect(unitText(1)).toBe('1.00');
    expect(unitText(null)).toBe('—');
    expect(shareText(0.833333)).toBe('83%');
    expect(shareText(1)).toBe('100%');
    expect(atrText(0.36)).toBe('0.36 ATR');
    expect(atrText(null)).toBe('—');
  });

  it('종목 등급 칸 = 지금 등급 · 점수 · 범위, 옛 표 기록은 표지와 까닭', () => {
    const [cand] = kr();
    expect(gradeCell(cand, 'GRADE')).toMatchObject({ text: 'S 0.81', sub: '범위 83%', old: false });
    const [, old] = us();
    const g = gradeCell(old, 'GRADE_US');
    expect(g).toMatchObject({ text: 'A 0.60', old: true });
    expect(g.tip).toContain('옛 표(GRADE) 기록 — 지금 표 GRADE_US 기록이 아직 없음');
    expect(scoreWord({ ...cand, grade: null })).toBe('등급 — 0.81');
  });

  it('S 누적 = 서버 날 수 그대로 + 첫날~마지막 날(하루면 그날)', () => {
    const [cand, , , waiting] = kr();
    expect(sCell(cand).text).toBe('S 3일');
    expect(sCell(cand).sub).toMatch(/^(10\.29~11\.03|2026\.10\.29~2026\.11\.03)$/);
    expect(sCell(waiting).sub).toMatch(/^(10\.30|2026\.10\.30)$/);
    expect(sCell({ ...waiting, s_days: null }).text).toBe('—');
  });

  it('셋업 칸: A·B = 등급 · 점수 + 셋업 이름(툴팁 = 전략), C·D = 글자 + 점수 없음, 카드 없고 셋업 없음 = 셋업 없음, 모름 = 서버 사유', () => {
    const [cand, held, below, waiting] = kr();
    expect(setupCell(cand)).toEqual({ text: 'A 0.71', sub: '스윙 눌림 분할 진입', tip: '스윙 눌림 매수 1.6.0' });
    expect(setupCell(held)).toMatchObject({ text: 'C', sub: '점수 없음' });
    expect(setupCell(below)).toMatchObject({ text: 'D', sub: '점수 없음' });
    expect(setupCell(below).tip).toContain('점수 · 셋업 · 전략 행 없음');
    expect(setupCell(waiting)).toEqual({ text: '셋업 없음', sub: null, tip: null });
    const [, unknown] = us();
    expect(setupCell(unknown).text).toBe('—');
    expect(setupCell(unknown).tip).toContain('HOT 수요 문서');
    expect(setupCell({ ...waiting, status: null, reasons: { status: '러너 사실을 읽지 못함' } }).text).toBe('러너 사실을 읽지 못함');
    expect(strategyWord('S03S_SWING_PULLBACK_BUY')).toBe('스윙 눌림 매수');
  });

  it('진입까지 칸 = 러너 거리 + 그 전략, 셋업 없음, 아니면 — 와 서버 사유(줄 없음 · 문서 낡음)', () => {
    const [cand, , below, waiting] = kr();
    expect(entryCell(cand)).toEqual({ text: '0.36 ATR', sub: '스윙 눌림 매수', tip: null });
    expect(entryCell(waiting)).toEqual({ text: '셋업 없음', sub: null, tip: null });
    expect(entryCell(below)).toEqual({ text: '—', sub: null, tip: '진입선이 아직 없음(시나리오 전)' });
    expect(entryCell(us()[0]).tip).toContain('400초 전');
    expect(entryCell({ ...below, reasons: {} }).tip).toBe(NO_REASON);
  });

  it('상태 칸 = 상태 글자, 모르면 — 와 사유 · 거르기는 서버 순서 그대로 빼기만', () => {
    const rows = kr();
    expect(rows.map((r) => statusCell(r).text)).toEqual(['후보', '보유', '셋업 있음·등급 미달', '셋업 대기']);
    expect(statusCell({ ...rows[0], status: null, reasons: { status: '러너 상태 폴더를 읽지 못함' } })).toEqual({ text: '—', tip: '러너 상태 폴더를 읽지 못함' });
    expect(rowsOf(rows, 'all').map((r) => r.code)).toEqual(['017890', '068270', '259960', '036570']);
    expect(rowsOf(rows, 'WAITING').map((r) => r.code)).toEqual(['036570']);
    expect(Object.values(STATUS_SHORT)).toEqual(['후보', '보유', '셋업 미달', '대기']);
  });

  it('폰 행: 회색 줄 = 상태 머리 · 셋업 · 진입 거리(후보만 강조) · 날짜 한 칸', () => {
    const [cand, held, below, waiting] = kr();
    expect(phoneLine(cand)).toEqual({ text: '오늘 후보 · 셋업 A 0.71 · 스윙 눌림 분할 진입 · 0.36 ATR', accent: true });
    expect(phoneLine(held)).toEqual({ text: '보유 중 · 셋업 C', accent: false });
    expect(phoneLine(below)).toEqual({ text: '셋업 D', accent: false });
    expect(phoneLine(waiting)).toEqual({ text: '셋업 없음', accent: false });
    expect(phoneLine({ ...waiting, status: null, reasons: { status: '러너 사실을 읽지 못함' } })).toEqual({ text: '러너 사실을 읽지 못함', accent: false });
    expect(dateWord('2026-10-23', 2026)).toBe('10.23');
    expect(dateWord('20251023', 2026)).toBe('2025.10.23');
  });

  it('폰 묶음(10-27): 상태 묶음 순서 · 묶음 안 줄은 상태 말을 되풀이하지 않음 — 셋업 · 진입 거리 · S 누적', () => {
    const [cand, held, below, waiting] = kr();
    const groups = groupInOrder([waiting, below, cand, held, { ...waiting, status: null }], honeyGroupOf, HONEY_GROUP_ORDER);
    expect(groups.map((g) => HONEY_GROUP_LABEL[g.key])).toEqual(['오늘 후보', '보유', '셋업 있음·등급 미달', '셋업 대기', '상태 없음']);
    expect(phoneGroupLine(cand)).toBe('셋업 A 0.71 · 스윙 눌림 분할 진입 · 0.36 ATR · S 3일');
    expect(phoneGroupLine(below)).toBe('셋업 D · S 2일');
    expect(phoneGroupLine(waiting)).toBe('셋업 없음 · S 1일');
    expect(phoneGroupLine({ ...waiting, live_setup: null, s_days: null })).toBeNull();
    expect(phoneGroupLine({ ...waiting, status: null, reasons: { status: '러너 사실을 읽지 못함' } })).toBe('러너 사실을 읽지 못함');
  });
});
