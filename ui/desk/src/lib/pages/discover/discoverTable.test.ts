/**
 * 꿀종목 표 부품(honey.2026-10-26.1) — 거르기는 서버 행을 빼기만, 항목 칸은 서버 f · 원인 코드의 사전 말, 상태 칸은 러너 카드 값 그대로.
 * 입력 = 견본(fixtures/honey.ts — 네 상태 · 미장 행)을 골든 봉투에 넣어 가드에 통과시킨 행.
 */
import { describe, expect, it } from 'vitest';
import { NO_REASON } from '../../blank';
import { parseScreener } from '../../data/discover';
import { HONEY_DISCOVER } from '../../fixtures/honey';
import { fixtureTopic } from '../../fixtures/index';
import { UNKNOWN_TERM } from '../../glossary';
import { groupInOrder } from '../../widgets/phoneList';
import {
  HONEY_GROUP_LABEL,
  HONEY_GROUP_ORDER,
  STATUS_SHORT,
  causeText,
  columnCause,
  dateWord,
  honeyGroupOf,
  itemCell,
  itemColumns,
  itemLabel,
  phoneGroupLine,
  phoneLine,
  priceFacts,
  rowTags,
  rowsOf,
  scoreWord,
  shareText,
  signedPct,
  sinceCell,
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
  it('항목 칸 = 행이 실은 항목만 — 국장 5칸, 미장은 서프라이즈가 맨 뒤(국장 칸 자리가 밀리지 않음)', () => {
    expect(itemColumns(kr())).toEqual(['earn_growth', 'quality', 'catalyst_filing', 'insider_treasury', 'adverse_clear']);
    expect(itemColumns(us())).toEqual(['earn_growth', 'quality', 'catalyst_filing', 'insider_treasury', 'adverse_clear', 'earn_surprise']);
    expect(itemColumns(kr()).map(itemLabel)).toEqual(['이익 성장', '현금·저평가', '촉매 공시', '자사주·내부자', '악재 없음']);
    expect(itemLabel('earn_surprise')).toBe('실적 서프라이즈');
    expect(itemColumns([])).toEqual([]);
  });

  it('항목 칸: 아는 값 = 서버 판정 말(값은 툴팁), 말 없는 이전 서버 = f 두 자리(내림), 모르는 값 = 원인의 사전 말, 행에 없는 항목 = 서버가 보내지 않았다고', () => {
    const [cand, , below, waiting] = kr();
    expect(itemCell(cand, 'quality')).toMatchObject({ text: '강함', known: true });
    expect(itemCell(cand, 'quality').tip).toContain('0.90');
    // 판정 말이 없는 이전 서버 = 값 두 자리 그대로.
    const old = { ...cand, items: cand.items.map((x) => ({ ...x, word: null })) };
    expect(itemCell(old, 'quality')).toMatchObject({ text: '0.90', known: true });
    expect(itemCell(cand, 'catalyst_filing')).toMatchObject({ text: '원천이 기간 안에서 시작 — 기간 부족', known: false });
    expect(itemCell(below, 'insider_treasury').text).toBe('그 항목 행 없음');
    expect(itemCell(waiting, 'adverse_clear').text).toBe('판정 회차에 원인 기록 없음');
    expect(itemCell(cand, 'earn_surprise')).toEqual({ text: '—', known: false, tip: NO_REASON });
    // 원인 코드 글자는 화면에 내지 않는다(FIX-1025 E13) — 사전에 없으면 사전 규칙의 말.
    expect(causeText('BRAND_NEW_CAUSE')).toBe(UNKNOWN_TERM);
    expect(causeText(null)).toBe(NO_REASON);
    expect(causeText('SEC_FILER_READ_STALE')).toBe('공시 제출자 읽기가 오래됨(SEC)');
  });

  it('점수 · 범위는 내림(0.749 를 0.75 로 올려 S 경계를 넘어 보이게 하지 않는다)', () => {
    expect(unitText(0.749)).toBe('0.74');
    expect(unitText(0.855556)).toBe('0.85');
    expect(unitText(1)).toBe('1.00');
    expect(unitText(0.29)).toBe('0.29');
    expect(unitText(null)).toBe('—');
    expect(shareText(0.888889)).toBe('88%');
    expect(shareText(1)).toBe('100%');
  });

  it('상태 칸: 후보 = 카드 등급 · 셋업, 셋업 있음·등급 미달 = 아래에 카드 등급 · 셋업, 보유 · 셋업 대기 = 글자만, 툴팁 = 전략 이름 버전', () => {
    const [cand, held, below, waiting] = kr();
    expect(statusCell(cand)).toEqual({ text: '후보 A · 스윙 눌림 분할 진입', sub: null, tip: '스윙 눌림 매수 1.6.0' });
    expect(statusCell(held)).toEqual({ text: '보유', sub: null, tip: null });
    expect(statusCell(below)).toEqual({ text: '셋업 있음·등급 미달', sub: 'C · 베이스 돌파', tip: '스윙 돌파 1.10.0' });
    expect(statusCell(waiting)).toEqual({ text: '셋업 대기', sub: null, tip: null });
    expect(statusCell(us()[0]).text).toBe('후보 B · 돌파 후 눌림 매수');
    expect(strategyWord('S03S_SWING_PULLBACK_BUY')).toBe('스윙 눌림 매수');
  });

  it('꼬리표 = true 만(false · null 은 표지 없음) · 거르기는 서버 순서 그대로 빼기만', () => {
    const rows = kr();
    expect(rows.map(rowTags)).toEqual([['pullback', 'near_high'], ['near_high'], [], ['cheap']]);
    expect(rowsOf(rows, 'all', 'all').map((r) => r.code)).toEqual(['005930', '000660', '035420', '051910']);
    expect(rowsOf(rows, 'all', 'near_high').map((r) => r.code)).toEqual(['005930', '000660']);
    expect(rowsOf(rows, 'WAITING', 'all').map((r) => r.code)).toEqual(['051910']);
    expect(rowsOf(rows, 'HELD', 'cheap')).toEqual([]);
  });

  it('가격 위치 · 편입 = 서버 값 그대로(날 수를 화면이 세지 않는다), 없으면 서버 사유는 툴팁', () => {
    const [cand, , below] = kr();
    expect(priceFacts(cand)).toMatchObject({ ext200: '200일선 +4.1%', offHigh: '고점 −12.3%' });
    expect(priceFacts(below)).toMatchObject({ ext200: '200일선 —', offHigh: '고점 —' });
    expect(priceFacts(below).tip).toContain('일봉 이력 부족 — 200봉 미만');
    expect(sinceCell(cand).text).toBe('편입 4일째');
    expect(sinceCell(cand).sub).toMatch(/^(10\.20|2026\.10\.20)부터$/);
    expect(signedPct(-8)).toBe('−8.0%');
    expect(signedPct(0)).toBe('0.0%');
    expect(dateWord('2026-10-23', 2026)).toBe('10.23');
    expect(dateWord('20251023', 2026)).toBe('2025.10.23');
  });

  it('폰 행: 큰 숫자 = 등급 · 점수(내림), 회색 줄 = 상태 말(후보만 강조) · 셋업 대기는 꼬리표, 칩 이름은 짧게', () => {
    const [cand, held, below, waiting] = kr();
    expect(scoreWord(cand)).toBe('S 0.85');
    expect(scoreWord({ ...cand, grade: null })).toBe('등급 — 0.85');
    expect(phoneLine(cand)).toEqual({ text: '오늘 후보 A · 스윙 눌림 분할 진입', accent: true });
    expect(phoneLine(held)).toEqual({ text: '보유 중', accent: false });
    expect(phoneLine(below)).toEqual({ text: '셋업 있음 · 등급 C · 베이스 돌파', accent: false });
    expect(phoneLine(waiting)).toEqual({ text: '셋업 대기 · 싸다', accent: false });
    expect(phoneLine({ ...waiting, status: null, reasons: { status: '러너 사실을 읽지 못함' } })).toEqual({ text: '러너 사실을 읽지 못함', accent: false });
    expect(Object.values(STATUS_SHORT)).toEqual(['후보', '보유', '셋업 미달', '대기']);
  });

  it('폰 묶음(10-27): 상태 묶음 순서 · 묶음 안 줄은 상태 말을 되풀이하지 않음 — 카드 등급 · 셋업, 업종 · 꼬리표', () => {
    const [cand, held, below, waiting] = kr();
    const groups = groupInOrder([waiting, below, cand, held, { ...waiting, status: null }], honeyGroupOf, HONEY_GROUP_ORDER);
    expect(groups.map((g) => HONEY_GROUP_LABEL[g.key])).toEqual(['오늘 후보', '보유', '셋업 있음·등급 미달', '셋업 대기', '상태 없음']);
    expect(phoneGroupLine(cand)).toBe('등급 A · 스윙 눌림 분할 진입');
    expect(phoneGroupLine(below)).toBe('등급 C · 베이스 돌파');
    expect(phoneGroupLine({ ...waiting, sector: '화학' })).toBe('화학 · 싸다');
    expect(phoneGroupLine({ ...waiting, sector: null })).toBe('싸다');
    expect(phoneGroupLine({ ...waiting, tags: { cheap: false, pullback: false, near_high: false }, sector: '화학' })).toBe('화학');
    expect(phoneGroupLine({ ...waiting, tags: { cheap: null, pullback: false, near_high: false }, sector: null })).toBeNull();
    expect(phoneGroupLine({ ...waiting, status: null, reasons: { status: '러너 사실을 읽지 못함' } })).toBe('러너 사실을 읽지 못함');
  });
});

describe('열 전체가 같은 원인으로 모르는 값 = 열 머리에 한 번(11-02 화면 점검)', () => {
  it('모든 행이 같은 원인 = 그 원인 말, 아는 값이 하나라도 있거나 원인이 다르거나 행이 없으면 null', () => {
    const rows = kr();
    const same = rows.map((r) => ({ ...r, items: r.items.map((x) => (x.id === 'catalyst_filing' ? { ...x, f: null, cause: rows[0]!.items.find((y) => y.id === 'catalyst_filing')!.cause } : x)) }));
    expect(columnCause(same, 'catalyst_filing')).toBe('원천이 기간 안에서 시작 — 기간 부족');
    expect(columnCause(same, 'quality')).toBeNull();
    const mixed = same.map((r, i) => (i === 0 ? { ...r, items: r.items.map((x) => (x.id === 'catalyst_filing' ? { ...x, cause: 'SOMETHING_ELSE' } : x)) } : r));
    expect(columnCause(mixed, 'catalyst_filing')).toBeNull();
    expect(columnCause([], 'catalyst_filing')).toBeNull();
  });
});
