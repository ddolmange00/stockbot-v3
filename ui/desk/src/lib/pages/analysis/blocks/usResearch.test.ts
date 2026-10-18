import { describe, expect, it } from 'vitest';
import { onlyStopped, researchReason, stoppedSources } from './usResearch';

const STOP = {
  source: 'usaspending',
  code: 'USASPENDING_TERMS_STOPPED',
  text: '연방 Award(USAspending)는 약관 불명(B7 — D&B 데이터 체계적 수집 금지 조항)으로 읽지 않음 — 저장된 행은 보존하되 표시하지 않음',
};
const PART = `${STOP.code}: ${STOP.text}`;

describe('미국 리서치 사유 — 약관으로 멈춘 원천(서버 stopped_sources[])은 툴팁에만', () => {
  it('섞인 사유 = 멈춘 원천의 부분을 뺀 나머지만 화면에, 툴팁은 코드 없는 서버 문장', () => {
    const r = researchReason(`openFDA 최근 읽기 2026-10-01 — 14일 넘음; ${PART}`, [STOP]);
    expect(r.shown).toBe('openFDA 최근 읽기 2026-10-01 — 14일 넘음');
    expect(r.stopped).toEqual([STOP.text]);
    expect(onlyStopped(r, [])).toBe(false);
    // 멈춘 부분이 앞에 와도 이음표만 정리된다.
    expect(researchReason(`${PART}; ClinicalTrials 행 없음`, [STOP]).shown).toBe('ClinicalTrials 행 없음');
  });

  it('멈춘 원천뿐이고 기록이 없으면 그 구성은 화면에서 뺀다', () => {
    const r = researchReason(PART, [STOP]);
    expect(r.shown).toBeNull();
    expect(onlyStopped(r, [])).toBe(true);
    expect(onlyStopped(r, [{ id: 'x' }])).toBe(false);
  });

  it('stopped_sources 가 없으면(옛 서버 · 멈춘 원천 없음) 사유 문장 그대로 — 화면이 코드를 찾아 쪼개지 않는다', () => {
    expect(researchReason(PART, stoppedSources(undefined)).shown).toBe(PART);
    expect(researchReason(null, [])).toEqual({ shown: null, stopped: [] });
    expect(researchReason('정규화 회사명이 정확히 일치하는 공식 행이 없습니다.', []).shown).toBe('정규화 회사명이 정확히 일치하는 공식 행이 없습니다.');
    expect(stoppedSources([STOP, { source: 1 }, null])).toEqual([STOP]);
  });
});
