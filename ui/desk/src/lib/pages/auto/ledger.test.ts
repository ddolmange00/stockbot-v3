/**
 * §18 포트폴리오 · 복기·검증 — 가드와 단계 5 완료 조건("§7 이동 항목 전부 새 위치에서 확인").
 * 입력은 Rust 생산자 골든(`surface_review.rs` — 실제 쓰기 경로로 채운 상태 폴더를 요청 때 읽은 값)이다.
 */
import { describe, expect, it } from 'vitest';
import { ContractError } from '../../data/contracts';
import { parseRuntimeDetail, runtimePath, type RuntimePortfolioData, type RuntimeReviewData, type ZonedGap } from '../../data/runtime';
import { fixtureRuntime } from '../../fixtures/index';
import { ends, feedbackMeta, gapLabel, sealedSeries, shareText } from './ledger';

type Loose = Record<string, any>;

function portfolio(market: 'KR' | 'US'): RuntimePortfolioData {
  const env = parseRuntimeDetail('portfolio', structuredClone(fixtureRuntime('a', { kind: 'portfolio', market })));
  if (env.schema !== 'ui.runtime_portfolio.v1') throw new Error(env.schema);
  return env.data;
}

function review(market: 'KR' | 'US'): RuntimeReviewData {
  const env = parseRuntimeDetail('review', structuredClone(fixtureRuntime('a', { kind: 'review', market })));
  if (env.schema !== 'ui.runtime_review.v1') throw new Error(env.schema);
  return env.data;
}

describe('생산자 골든은 §18 가드를 통과한다(두 시장 같은 깊이)', () => {
  it('P2 자산 곡선(세대 20) — 점은 오래된 것부터 그대로, 평가 없는 세션은 null + 사유, 빈 미장은 공백 사유와 gap 유지', () => {
    const kr = portfolio('KR').nav_history;
    expect(kr?.basis).toBe('SESSION_CLOSE');
    expect(kr?.points.map((p) => p.session_date)).toEqual(['2023-11-15', '2023-11-16']);
    expect(kr?.points[0].flow_basis).toBe('OPENING_IMMUTABLE');
    expect(kr?.points[1].valuation_nav).toBeNull();
    expect(kr?.points[1].valuation_blank_reason).toBeTruthy();
    expect(kr?.valuation_drawdown?.max_drawdown).toBeNull();
    // 빈 세션의 뜻 = 기록되지 않음 ≠ 장부 없음, 봉인 장부의 자리(sessions)까지 — SB-62(e95c4a8e1) 문구
    expect(kr?.not_recorded_rule).toContain('기록되지 않은 것이지 장부가 없다는 뜻이 아니다');
    expect(kr?.not_recorded_rule).toContain('sessions');
    expect(portfolio('KR').gaps.map((g) => g.field)).not.toContain('equity_curve');
    const us = portfolio('US');
    expect(us.nav_history?.points).toEqual([]);
    expect(us.nav_history?.blank_reason).toBeTruthy();
    expect(us.nav_history?.not_recorded_rule).toBe(kr?.not_recorded_rule);
    expect(us.gaps.map((g) => g.field)).toContain('equity_curve');
  });

  it('국장 — 청산 1 · 보유 1 · 봉인 세션 1 · trial 1, 원장 실현 = 계좌 실현', () => {
    const p = portfolio('KR');
    const r = review('KR');
    expect(p.account?.currency).toBe('KRW');
    expect(p.holdings?.length).toBe(1);
    expect(p.attribution?.reconciled).toBe(true);
    expect(p.attribution?.ledger_realized_total).toBe(p.account?.realized_pnl);
    expect(r.closed_trades?.length).toBe(1);
    expect(r.closed_trades?.[0].realized_pnl).toBe(p.account?.realized_pnl);
    expect(r.sessions?.rows.filter((s) => s.sealed_at !== null).length).toBe(1);
    expect(r.trials?.rows[0].capsules.length).toBe(1);
    for (const d of [p, r]) expect(d.defects).toEqual([]);
  });

  it('미장 — 같은 모델, 빈 장부는 0 행이라는 사실(구획이 null 이 아니다)', () => {
    const p = portfolio('US');
    const r = review('US');
    expect(p.account?.currency).toBe('USD');
    expect(p.holdings).toEqual([]);
    expect(p.sessions?.rows).toEqual([]);
    expect(r.closed_trades).toEqual([]);
    expect(r.shadow_results?.rows).toEqual([]);
    expect(r.trials?.rows).toEqual([]);
  });

  it('봉인 전 세션은 장부가 null + 사유 — 곡선 점에서 빠진다(0 으로 그리지 않는다)', () => {
    const rows = review('KR').sessions?.rows ?? [];
    const open = rows.find((s) => s.sealed_at === null);
    expect(open?.books).toBeNull();
    expect(open?.blank_reason).toBeTruthy();
    expect(sealedSeries(rows).length).toBe(rows.length - 1);
  });

  it('금액이 10진 문자열이 아니면 계약 불일치(숫자로 받지 않는다)', () => {
    const raw = structuredClone(fixtureRuntime('a', { kind: 'portfolio', market: 'KR' })) as Loose;
    raw.data.allocation.book_at_cost = 10002890;
    expect(() => parseRuntimeDetail('portfolio', raw)).toThrow(ContractError);
  });

  it('주소는 시장 하나씩', () => {
    expect(runtimePath({ kind: 'portfolio', market: 'US' })).toBe('/api/v1/runtime/portfolio?market=US');
    expect(runtimePath({ kind: 'review', market: 'KR' })).toBe('/api/v1/runtime/review?market=KR');
  });
});

/**
 * 단계 5 완료 조건 — plan/UI.md §7 에서 자동매매 · 포트폴리오 / 복기·검증으로 옮기기로 한 항목(+ 2026-09-26 Shadow 가상 장부)이
 * 새 자리에 있다: 값이면 그 칸의 필드, 생산자가 없으면 서버가 그 칸에 둔 공백 줄. 화면은 둘 다 그 칸에 그린다.
 */
const MOVED: { item: string; tab: 'portfolio' | 'review'; zone: string; value?: (p: RuntimePortfolioData, r: RuntimeReviewData) => unknown; gap?: string }[] = [
  { item: '브리핑 · 벤치마크 레이스', tab: 'portfolio', zone: 'P2', gap: 'benchmark_race' },
  { item: '브리핑 · 외부 컨텍스트 신호 적중 점수판', tab: 'review', zone: 'R2', gap: 'external_signal_scorecard' },
  { item: '포트폴리오 · 지평 슬리브 배치(목표 vs 실보유)', tab: 'portfolio', zone: 'P3', value: (p) => p.allocation?.by_sleeve, gap: 'sleeve_targets' },
  { item: '포트폴리오 · 세부 배치 근거', tab: 'portfolio', zone: 'P5', gap: 'placement_rationale' },
  { item: '포트폴리오 · 구축 계획 VALID', tab: 'portfolio', zone: 'P5', gap: 'build_plan_status' },
  { item: '포트폴리오 · 보유 서술 커버리지', tab: 'review', zone: 'R2', gap: 'holding_narrative_coverage' },
  { item: '포트폴리오 · 슬리브 규율 표', tab: 'portfolio', zone: 'P5', gap: 'sleeve_discipline' },
  { item: '포트폴리오 · 시장 범위', tab: 'portfolio', zone: 'P5', gap: 'market_scope' },
  { item: '포트폴리오 · 전이 트리거', tab: 'portfolio', zone: 'P5', gap: 'transition_triggers' },
  { item: '포트폴리오 · 지표 선행 포지셔닝(D-1)', tab: 'portfolio', zone: 'P5', gap: 'pre_event_positioning' },
  { item: '포트폴리오 · 미장 비교군(LLM 증분가치)', tab: 'review', zone: 'R2', gap: 'llm_comparison' },
  { item: '포트폴리오 · 비교군 DETERMINISTIC_BASELINE', tab: 'review', zone: 'R2', gap: 'deterministic_baseline' },
  { item: '포트폴리오 · 기여 하위 5', tab: 'portfolio', zone: 'P6', value: (p) => p.attribution?.by_instrument },
  { item: '포트폴리오 · 충전 배분', tab: 'portfolio', zone: 'P3', gap: 'top_up_allocation' },
  { item: '포트폴리오 · 셋업·등급·상황·레짐×방향·LLM arm 표 5개', tab: 'review', zone: 'R2', gap: 'setup_tables' },
  { item: '포트폴리오 · 태그 lift 상위 8', tab: 'review', zone: 'R2', gap: 'tag_edge' },
  { item: '포트폴리오 · 채택 적중률 시계열', tab: 'review', zone: 'R2', gap: 'adoption_hit_series' },
  { item: '계좌 · Shadow 가상 장부(2026-09-26 대표님 결정)', tab: 'portfolio', zone: 'P4', value: (p) => p.holdings },
];

describe('§7 이동 항목이 전부 새 위치에 있다(두 시장)', () => {
  for (const market of ['KR', 'US'] as const) {
    it(market, () => {
      const p = portfolio(market);
      const r = review(market);
      for (const m of MOVED) {
        const gaps: ZonedGap[] = m.tab === 'portfolio' ? p.gaps : r.gaps;
        const hasValue = m.value ? m.value(p, r) !== null && m.value(p, r) !== undefined : false;
        const hasGap = m.gap ? gaps.some((g) => g.field === m.gap && g.zone === m.zone) : false;
        expect(hasValue || hasGap, `${m.item} → ${m.tab} ${m.zone}`).toBe(true);
        if (m.gap) expect(gapLabel(m.gap), m.gap).not.toBe(m.gap);
      }
    });
  }
});

describe('표시 계산(값을 만들지 않는다)', () => {
  it('bp 정수 → % 표기', () => {
    expect(shareText(9979)).toBe('99.79%');
    expect(shareText(5)).toBe('0.05%');
    expect(shareText(null)).toBe('—');
  });

  it('서버 정렬의 앞 n · 뒤 n 은 겹치지 않는다', () => {
    expect(ends([1, 2, 3], 5)).toEqual({ top: [1, 2, 3], bottom: [] });
    expect(ends([1, 2, 3, 4, 5, 6, 7], 3)).toEqual({ top: [1, 2, 3], bottom: [7, 6, 5] });
  });
});

describe('복기 피드백 머리글(검수 G-11)', () => {
  it('서버 상태를 센 것 그대로 — 전부 미해당이면 표본 미달이라고 하지 않는다', () => {
    expect(feedbackMeta([{ status: 'NOT_FIRED' }, { status: 'NOT_FIRED' }])).toEqual({ tone: 'muted', text: '미해당 2' });
    expect(feedbackMeta([{ status: 'FIRED' }, { status: 'INSUFFICIENT_SAMPLE' }])).toEqual({ tone: 'warn', text: '해당 1 · 표본 미달 1' });
    expect(feedbackMeta([{ status: 'INSUFFICIENT_SAMPLE' }])).toEqual({ tone: 'muted', text: '표본 미달 1' });
    expect(feedbackMeta([])).toBeNull();
  });
});
