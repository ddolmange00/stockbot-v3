/** 서버 사유의 개발 글자 → 화면 말(2026-10-26 폰 점검의 실제 문장) — 사람 말은 그대로, 원문은 툴팁용 `raw`. */
import { describe, expect, it } from 'vitest';
import { plainWords } from './plainWords';

describe('plainWords', () => {
  it('원천 미연결 영어 문장 → 원천 이름 + 말', () => {
    expect(plainWords('consensus provider not configured')).toEqual({ text: '컨센서스 원천이 아직 연결되지 않음', raw: 'consensus provider not configured' });
    expect(plainWords('investor_flow provider not configured').text).toBe('투자자 수급 원천이 아직 연결되지 않음');
    expect(plainWords('brand_new provider not configured').text).toBe('원천이 아직 연결되지 않음');
  });

  it('괄호 속 코드 이름 · 경로는 괄호째 뺀다', () => {
    const v = plainWords('밸류에이션은 1단만 내고 심층 문서의 값은 쓰지 않음(1단이 없는 까닭은 analysis.stage1)');
    expect(v.text).toBe('밸류에이션은 1단만 내고 심층 문서의 값은 쓰지 않음');
    expect(v.raw).toContain('analysis.stage1');
    expect(plainWords('1단 전 종목 분석이 KR 에 아직 없음 (data/lake/analysis/analysis_universe)').text).toBe('1단 전 종목 분석이 KR 에 아직 없음');
    // 꿀종목 판정 전(honey.rs HONEY_MISSING, 10-26 폰 점검)
    expect(plainWords('꿀종목 판정 행 없음 — 장전 종목 판정 작업이 아직 첫 판정을 쓰지 않음 (features/scrin_honey)').text).toBe('꿀종목 판정 행 없음 — 장전 종목 판정 작업이 아직 첫 판정을 쓰지 않음');
  });

  it('키=코드 조각 · 긴 지문은 빼고 끝 구두점을 정리', () => {
    expect(plainWords('구조화 공시 일부 미확인: accnutAdtorNmNdAdtOpinion=UNAVAILABLE').text).toBe('구조화 공시 일부 미확인');
    expect(plainWords('원문 지문 3f9a0c1d2e4b5a6978695a4b3c2d1e0f 확인').text).toBe('원문 지문 확인');
  });

  it('사람 말 · 숫자 · 소수는 그대로(바뀐 것이 없으면 raw = null)', () => {
    expect(plainWords('같은 섹터에 값 있는 종목 1개 — 최소 8개')).toEqual({ text: '같은 섹터에 값 있는 종목 1개 — 최소 8개', raw: null });
    expect(plainWords('점수 0.85 · 범위 88%').raw).toBeNull();
    expect(plainWords(null)).toEqual({ text: '', raw: null });
  });

  it('데스크 폭(on = false)은 원문 그대로', () => {
    expect(plainWords('consensus provider not configured', false)).toEqual({ text: 'consensus provider not configured', raw: null });
  });

  it('코드뿐인 사유는 빈 글 대신 안내', () => {
    expect(plainWords('analysis.stage1').text).toBe('서버 사유가 개발 기록뿐 — 원문은 툴팁');
  });
});
