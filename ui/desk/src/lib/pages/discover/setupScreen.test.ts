/**
 * 셋업 검색(`/discover/setups`, plan/UI.md §5.3 셋업 · STR-31 §6) — 요약·거름은 서버 facets 건수 그대로(화면이 세지 않음),
 * 행 순서·값은 서버 그대로, 코드는 용어집 문장, 요청 주소와 견본 거름.
 */
import { describe, expect, it } from 'vitest';
import { detailPath } from '../../data/candidateDetail';
import { SETUP_BUCKETS, SETUP_STATES, parseSetupScreen } from '../../data/setups';
import { fixtureSetups } from '../../fixtures';
import { term } from '../../glossary';
import { PAGES } from '../../nav';
import { NO_FILTERS, activeFilters, analysisHref, filterOptions, rowView, runnerTarget, summaryLine } from './setupScreen';

const kr = () => parseSetupScreen(fixtureSetups('a', { kind: 'setups', market: 'KR', ...NO_FILTERS })).data;

describe('요약 · 거름', () => {
  it('맨 위 한 줄 = 원형별 · 버킷별 · 러너 보유(서버 건수 그대로)', () => {
    expect(summaryLine(kr())).toBe('원형 — 돌파 1 · 눌림 1 · 지지 1 / 버킷 — 준비 2 · 관찰 1 / 러너 — 러너 후보 있음 1 · 러너 후보 없음 2');
  });

  it('거름 선택지 = 서버 값 + 건수, 말은 용어집 문장', () => {
    expect(filterOptions(kr(), 'timing')).toEqual([
      { value: 'T2', label: '장중 진입선 돌파 1' },
      { value: 'T4', label: '진입선 지정가 대기 2' },
    ]);
    expect(filterOptions(kr(), 'setup').map((o) => o.label)).toContain('하락추세 지지선 분할 매수 1');
  });

  it('걸린 거름을 사람 말로(0행 사유)', () => {
    expect(activeFilters(NO_FILTERS)).toBeNull();
    expect(activeFilters({ ...NO_FILTERS, timing: 'T4', bucket: 'WATCH' })).toBe('타이밍 진입선 지정가 대기 · 버킷 관찰');
  });

  it('미장 견본 = 0행 · 요약 없음 · gap 사유', () => {
    const us = parseSetupScreen(fixtureSetups('a', { kind: 'setups', market: 'US', ...NO_FILTERS })).data;
    expect(us.rows).toEqual([]);
    expect(summaryLine(us)).toBeNull();
    expect(us.gaps[0].reason).toContain('미장 셋업 스캔 실행 없음');
  });
});

describe('행', () => {
  it('서버 순서 그대로, 값은 서버, 코드는 용어집 문장', () => {
    const rows = kr().rows.map(rowView);
    expect(rows.map((r) => r.code)).toEqual(['005930', '000660', '035720']);
    expect(rows[0]).toMatchObject({
      name: '삼성전자',
      setup: '박스 돌파',
      timing: '장중 진입선 돌파',
      kind: '돌파 · 스윙 돌파(S04)',
      bucket: '준비',
      levels: '277,000 / 268,000 / 263,500',
      dist: '0.17 ATR',
      rank: '2',
      runner: '진입 감시',
    });
    expect(rows[2]).toMatchObject({ setup: '하락추세 지지선 분할 매수', rank: '—', runner: null, excluded: '러너 유니버스 밖' });
    // 적격이면 표지를 보이지 않는다(화면이 적격을 꾸미지 않음).
    expect(rows[0].excluded).toBeNull();
    expect(rows[2].excludedTip).toContain('배포 설정에 없는 종목');
  });

  it('행 → 종목분석 차트 탭(쿼리 없이 — 강조는 setupFocus 가 넘긴다)', () => {
    expect(analysisHref('KR', kr().rows[0])).toBe('/analysis/KR/005930/chart');
    expect(analysisHref('KR', { ...kr().rows[0], symbol: null })).toBeNull();
  });

  it('러너 후보 → 그 후보 서랍(후보 id — 스캔 목록·시장과 무관), 러너 후보가 없으면 null', () => {
    const [held, none] = kr().rows;
    expect(runnerTarget(held)).toEqual({ type: 'runtimeCandidate', id: 'cand:S04_SWING_BREAKOUT:005930:1791000000000000000' });
    expect(runnerTarget(none)).toBeNull();
  });
});

describe('요청 · 견본 · 탭', () => {
  it('주소 = /api/v1/setups?market= + 걸린 거름만(순서 고정)', () => {
    expect(detailPath({ kind: 'setups', market: 'KR', ...NO_FILTERS })).toBe('/api/v1/setups?market=KR');
    expect(detailPath({ kind: 'setups', market: 'US', setup: 'A2_BOX_BREAKOUT', timing: null, archetype: null, bucket: 'READY' })).toBe(
      '/api/v1/setups?market=US&setup=A2_BOX_BREAKOUT&bucket=READY',
    );
  });

  it('견본은 서버처럼 행에 거름을 걸고 facets 건수는 그대로 둔다', () => {
    const t4 = parseSetupScreen(fixtureSetups('a', { kind: 'setups', market: 'KR', ...NO_FILTERS, timing: 'T4' })).data;
    expect(t4.rows.map((r) => r.symbol)).toEqual(['000660', '035720']);
    expect(t4.facets.timing.find((f) => f.value === 'T2')?.count).toBe(1);
  });

  it('시장 후보 페이지에 셋업 탭', () => {
    const discover = PAGES.find((p) => p.id === 'discover');
    expect(discover?.tabs.map((t) => t.id)).toContain('setups');
  });
});

describe('용어집', () => {
  it('계약 값마다 제 사전의 문장이 있다(상태 · 버킷 · 러너 · 견본 facets 값)', () => {
    const missing = [
      ...SETUP_STATES.map((v) => ['setupState', v] as const),
      ...SETUP_BUCKETS.map((v) => ['setupBucket', v] as const),
      ...(['HELD', 'NONE'] as const).map((v) => ['setupRunner', v] as const),
      ...kr().facets.setup.map((f) => ['setup', f.value] as const),
      ...kr().facets.timing.map((f) => ['setupTiming', f.value] as const),
      ...kr().facets.archetype.map((f) => ['setupArchetype', f.value] as const),
    ].filter(([d, v]) => !term(d, v)?.known);
    expect(missing).toEqual([]);
  });
});
