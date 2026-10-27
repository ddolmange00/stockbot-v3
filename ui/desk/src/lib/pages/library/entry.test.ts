/** 자료실 목록 제목 — PDF 첫 줄의 상투 문구 · 날짜 · 장식은 빼고 회사 이름을 앞에(2026-10-26 정민님 폰 점검). */
import { describe, expect, it } from 'vitest';
import { cleanTitle, dateHead, reportHeadline } from './entry';

describe('PDF 제목 정리', () => {
  it('뜻 없는 제목은 null', () => {
    for (const t of ['Disclaimer', 'Prologue', '• • • • • •', '2026/8/18', '2026/7/31', '', null]) expect(cleanTitle(t)).toBeNull();
  });

  it('날짜 · 구분자 · 띄어 쓴 글자를 정리한다', () => {
    expect(cleanTitle('기업분석ㅣ2026.10.16')).toBe('기업분석');
    expect(cleanTitle('2026년 04월 24일 I 기업분석_스몰캡_Report')).toBe('기업분석 스몰캡 Report');
    expect(cleanTitle('I N V E S T O R  R E L A T I O N S  2 0 1 9')).toBe('INVESTOR RELATIONS 2019');
    expect(cleanTitle('기술 2026-117 2026.09.17.')).toBe('기술 2026-117');
    expect(cleanTitle('Investor Relations 2016')).toBe('Investor Relations 2016');
  });
});

describe('목록 제목', () => {
  const base = { name: null, symbol: null, title: null, broker: null, summary: null };
  it('회사 이름이 제목, 뜻 있는 PDF 제목 · 증권사는 둘째 줄', () => {
    expect(reportHeadline({ ...base, name: '모베이스전자', symbol: '012860', title: 'Disclaimer' }, '종목 리포트')).toEqual({ title: '모베이스전자', line: null });
    expect(reportHeadline({ ...base, name: '대원강업', symbol: '000430', title: '기업분석ㅣ2026.10.16', broker: '한국IR협의회' }, '종목 리포트')).toEqual({
      title: '대원강업',
      line: '기업분석 · 한국IR협의회',
    });
  });
  it('이름이 없으면 PDF 제목, 그것도 없으면 종류 · 요약이 있으면 요약이 둘째 줄', () => {
    expect(reportHeadline({ ...base, title: '전고점 돌파 매매' }, '전략 자료').title).toBe('전고점 돌파 매매');
    expect(reportHeadline({ ...base, title: 'Prologue' }, '미분류').title).toBe('미분류');
    expect(reportHeadline({ ...base, name: 'A', title: 'x', summary: { thesis: '요약 한 줄' } }, '종목 리포트').line).toBe('요약 한 줄');
  });
});

describe('폰 날짜 머리(10-27)', () => {
  it('오늘 · 올해 · 다른 해 · 날짜 없음', () => {
    expect(dateHead('2026-10-28', '2026-10-28')).toBe('오늘 · 10.28 수');
    expect(dateHead('2026-10-23', '2026-10-28')).toBe('10.23 금');
    expect(dateHead('2025-10-24', '2026-10-28')).toBe('2025.10.24 금');
    expect(dateHead(null, '2026-10-28')).toBe('날짜 없음');
    expect(dateHead('20261023', '2026-10-28')).toBe('날짜 없음');
  });
});
