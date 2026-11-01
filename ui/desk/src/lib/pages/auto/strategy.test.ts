/** 자동매매 › 전략 칸 글자(DESK-1101 §5-7) — 서버 값 그대로, 부호 · 낱말만 고른다. 견본 = 생산자 골든. */
import { describe, expect, it } from 'vitest';
import { fixtureRuntime } from '../../fixtures/index';
import { parseRuntimeDetail } from '../../data/runtime';
import type { StrategiesData, Strategy } from '../../data/strategies';
import { lotPnl, lotSourceTip, lotsText, metaLine, nameOf, outsideText, pickStrategy, pnlCell, setupNames, signedText } from './strategy';

const data = () => parseRuntimeDetail('strategies', structuredClone(fixtureRuntime('a', { kind: 'strategies', market: 'KR' }))).data as StrategiesData;
const row = (d: StrategiesData, key: string): Strategy => [...d.strategies, ...d.held].find((s) => s.key === key)!;

describe('전략 목록 칸', () => {
  it('이름 · 작은 줄(판 · 상태 · 진입 방식) · 로트 · 평가손익(서버 합, 부호와 색)', () => {
    const d = data();
    const s = row(d, 'S03S_SWING_PULLBACK_BUY@1.9.0');
    expect(nameOf(s)).toEqual({ text: '스윙 눌림 매수', known: true, tip: null });
    expect(metaLine(s)).toBe('1.9.0 · 신규 진입 · 지정가 걸어두기');
    expect(lotsText(s)).toBe('2로트');
    expect(pnlCell(s)).toEqual({ text: '+801,800', tone: 'up', tip: null });
    const human = row(d, 'HUMAN_MANUAL@1.0.0');
    expect(pnlCell(human)).toEqual({ text: '−224,900', tone: 'down', tip: null });
    // 체결 전만 든 전략 — 0 이 아니라 빈칸 + 서버 사유.
    const s09 = row(d, 'S09_VALUE_PULLBACK_BUY@1.9.0');
    expect(lotsText(s09)).toBe('0로트 · 체결 전 1');
    expect(pnlCell(s09).text).toBe('—');
    expect(pnlCell(s09).tip).toBeTruthy();
  });

  it('이름이 없으면 코드(흐림) + 사유', () => {
    const s = { ...row(data(), 'S03S_SWING_PULLBACK_BUY@1.9.0'), name: null, name_blank_reason: '데스크 패키지 이름표에 X 없음' };
    expect(nameOf(s)).toEqual({ text: 'S03S_SWING_PULLBACK_BUY', known: false, tip: '데스크 패키지 이름표에 X 없음' });
  });

  it('로트 한 줄 — 보유 손익 · 수익률, 체결 전은 빈칸, 러너 장부 값은 툴팁', () => {
    const d = data();
    const [first] = row(d, 'S03S_SWING_PULLBACK_BUY@1.9.0').holdings;
    expect(lotPnl(first)).toEqual({ pnl: { text: '+429,200', tone: 'up', tip: null }, pct: { text: '+6.00%', tone: 'up', tip: null } });
    expect(lotSourceTip(first)).toBeNull();
    const [shared] = row(d, 'S12_STRUCTURE_PULLBACK@1.6.0').holdings;
    expect(lotSourceTip(shared)).toContain('러너 장부');
    const [waiting] = row(d, 'S09_VALUE_PULLBACK_BUY@1.9.0').holdings;
    expect(lotPnl(waiting).pnl.text).toBe('');
    expect(lotSourceTip(waiting)).toContain('체결 전');
  });

  it('셋업 이름은 용어집 — 같은 셋업의 타이밍이 여럿이면 한 번', () => {
    expect(setupNames([{ code: 'C2_EMA10_PULLBACK', timing: 'T4_LIMIT_AT_LINE' }, { code: 'C2_EMA10_PULLBACK', timing: 'T2_LINE_CROSS' }, { code: 'C6_SURGE_PULLBACK', timing: 'T4_LIMIT_AT_LINE' }])).toEqual(['10일 지수선 눌림', '급등 뒤 눌림']);
  });

  it('고른 전략 — 없거나 사라지면 PC 는 첫 전략, 폰은 없음', () => {
    const d = data();
    const all = [...d.strategies, ...d.held];
    expect(pickStrategy(all, 'S04_SWING_BREAKOUT@1.8.0', true)?.version).toBe('1.8.0');
    expect(pickStrategy(all, 'GONE@1.0.0', true)?.key).toBe(all[0].key);
    expect(pickStrategy(all, null, false)).toBeNull();
  });

  it('세트 밖 로트 · 부호 글자', () => {
    expect(outsideText([])).toBeNull();
    expect(outsideText([{ strategy_id: 'OLD_X', name: '가', symbol: '000001' }])).toBe('배포 세트에 지금 판이 없는 전략의 로트 1개 — OLD_X');
    expect(signedText('0')).toBe('0');
    expect(signedText('35.64000000')).toBe('+35.64');
  });
});
