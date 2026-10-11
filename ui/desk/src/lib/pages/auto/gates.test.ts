/**
 * 러너 게이트 미리보기(정합 5)의 화면 말 — 서버 판정을 사전 말로 옮길 뿐, 모름·없음·실패를 섞지 않는가.
 */
import { describe, expect, it } from 'vitest';
import { fixtureRuntime } from '../../fixtures';
import { parseRuntimeGates, type GatesData } from '../../data/runtimeGates';
import { conditionCode, gateCell, gateLines, gateShort, multText, previewMeta, sizedLines } from './gates';

const data = (market: 'KR' | 'US'): GatesData => parseRuntimeGates(structuredClone(fixtureRuntime('a', { kind: 'gates', market }))).data;
const stamp = (at: string) => at.slice(11, 16);

describe('게이트 미리보기 화면 말', () => {
  it('막힘 = 게이트 · §15 사유 · 조건 말, 통과 = 수량(중재 전), 미리보기 안 됨 = 까닭', () => {
    const [refused, pass, not] = data('KR').preview!.items;
    expect(conditionCode(refused)).toBe('TRUTH_MISSING');
    expect(gateShort(refused)).toBe('종목 게이트 · 안전 거부 · 브로커 진실 없음(대조 기록 없음)');
    expect(gateShort(pass)).toBe('통과 · 33주(중재 전)');
    expect(gateShort(not)).toBe('미리보기 안 됨 · 이 러너 프로세스의 대기 판단 아직 없음(재기동 뒤 다음 판단까지)');
    // 조건에 코드가 없으면(세션 문장 등) 게이트·사유만.
    expect(gateShort({ ...refused, codes: ['GATE_3', 'SAFETY_DENY'], condition: 'session CLOSED: new risk only in REGULAR' })).toBe('종목 게이트 · 안전 거부');
  });

  it('크기 줄은 서버 숫자 그대로(자리 묶기·배수만)', () => {
    const pass = data('KR').preview!.items[1];
    expect(multText(850_000)).toBe('×0.85');
    expect(multText('1000000')).toBe('×1.00');
    expect(multText(null)).toBe('—');
    const lines = sizedLines(pass);
    expect(lines[0]).toBe('수량 33주 · 지정가 199,000 · 사다리 3단(첫 단)');
    expect(lines[1]).toBe('1R 예산 100,000 · 최종 배수 ×0.85');
    expect(lines).toContain('축 regime_mult ×1.00 · vol_mult ×0.85');
    expect(lines).toContain('거래대금(ADV) 상한 41000주');
    expect(gateLines(pass, stamp).at(-1)).toBe('판정 기록 00:25 · 대기 판단 00:24');
    const refused = data('KR').preview!.items[0];
    expect(gateLines(refused, stamp)[0]).toMatch(/^계획기 원문 — TRUTH_MISSING: /);
  });

  it('표 칸 — 실패 · 읽는 중 · 기준 기록 없음 · 이 후보 없음 · 판정을 섞지 않는다', () => {
    const kr = data('KR');
    const id = 'KR:005930:W01@1.0.0:base-1:DAYS:1';
    expect(gateCell(null, { status: 503, message: 'down' } as never, id, stamp).text).toBe('판독 실패');
    expect(gateCell(null, null, id, stamp)).toMatchObject({ text: '—', tip: '러너 게이트 미리보기 읽는 중' });
    expect(gateCell(data('US'), null, id, stamp).tip).toContain('기준 기록 없음');
    expect(gateCell(kr, null, 'KR:999999:X@1:s:DAYS:1', stamp).tip).toContain('이 후보가 없음');
    const cell = gateCell(kr, null, id, stamp);
    expect(cell).toMatchObject({ text: '종목 게이트 · 안전 거부 · 브로커 진실 없음(대조 기록 없음)', tone: 'warn' });
    expect(cell.tip).toContain('계획기 원문 — TRUTH_MISSING');
    expect(previewMeta(kr, stamp)).toBe('마지막 기록 00:31 · 15초마다 판정 · 바뀐 것만 기록 · 통과 수치 10분마다 갱신');
  });
});
