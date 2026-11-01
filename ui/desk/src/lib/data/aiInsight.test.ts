/** `ui.ai_insight.v1`(DESK-1101 P2-3) — 가드 · 요청 함수 · 실패 표시의 서버 값 그대로. */
import { afterEach, describe, expect, it, vi } from 'vitest';
import doneFixture from './__fixtures__/ai_insight_done.json';
import { failedInsight, insightPath, parseAiInsight, requestAiInsight } from './aiInsight';
import { activeRequest, reportBlocker } from './companyReport';
import { ContractError } from './guard';

const envOf = (): Record<string, any> => structuredClone(doneFixture) as Record<string, any>;

afterEach(() => vi.unstubAllGlobals());

describe('ui.ai_insight.v1', () => {
  it('끝난 분석 — 판단 · 관점 · 레벨 가격 · 손익비 · 시나리오 · 근거는 서버 값 그대로', () => {
    const d = parseAiInsight(envOf()).data;
    const ins = d.insight!;
    expect(ins.verdict_now).toBe('WAIT');
    expect(ins.views.map((v) => v.horizon)).toEqual(['INTRADAY', 'SWING', 'POSITION']);
    expect(ins.views[0]).toMatchObject({ stance: 'AVOID', entry: null, reward_risk: null });
    expect(ins.views[1].entry).toEqual({ kind: 'SUPPORT_BAND', words: '지지 구간', price: '1310000', band: ['1290000', '1310000'] });
    expect(ins.views[1].reward_risk).toBe(2.84);
    expect(ins.headline[0].facts[1]).toMatchObject({ label: 'KOSPI 외국인 5거래일 순매수', value: '-2,134억원' });
    expect(ins.watch_conditions[1].unresolved).toBe(1);
    expect(ins.scenario!.levels.map((l) => l.slot)).toEqual(['entry', 'stop', 'target1']);
    expect(ins.scenario!.levels[2].reason).toBeNull();
    expect(ins.scenario!.check).toBeNull();
    expect(ins.scenario!.check_blank_reason).toContain('공장 규칙 검사 없이');
    expect(ins.path.closes).toHaveLength(5);
    expect(ins.basis).toMatchObject({ candidate: false, current: true, stock_grade: 'S' });
    expect(d.request).toMatchObject({ again: false, facts_count: 168 });
    expect(reportBlocker(d)).toBeNull();
    expect(activeRequest(d)).toBeNull();
    expect(failedInsight(d)).toBeNull();
    expect(d.unknown_codes).toEqual([]);
  });

  it('인사이트가 없으면 사유가, 시나리오가 없으면 그 사유가, 지금 맞지 않으면 그 사유가 있어야 한다', () => {
    const none = envOf();
    none.data.insight = null;
    expect(() => parseAiInsight(none)).toThrow(ContractError);
    none.data.insight_blank_reason = '이 종목의 AI 인사이트가 아직 없음';
    expect(parseAiInsight(none).data.insight).toBeNull();

    const noScenario = envOf();
    noScenario.data.insight.scenario = null;
    expect(() => parseAiInsight(noScenario)).toThrow(ContractError);
    noScenario.data.insight.scenario_blank_reason = '시나리오 제안 없음 — 세 관점 모두 피함';
    expect(parseAiInsight(noScenario).data.insight!.scenario).toBeNull();

    const stale = envOf();
    stale.data.insight.basis.current = false;
    expect(() => parseAiInsight(stale)).toThrow(ContractError);
    stale.data.insight.basis.current_reason = '분석 뒤 봇 후보가 됨 — 눌림 매수';
    expect(parseAiInsight(stale).data.insight!.basis.current_reason).toContain('봇 후보가 됨');
  });

  it('모르는 판단 · 관점은 원문 그대로 두고 어휘 밖 값으로 센다', () => {
    const env = envOf();
    env.data.insight.verdict_now = 'MAYBE';
    env.data.insight.views[2].stance = 'HOLD';
    const d = parseAiInsight(env).data;
    expect(d.insight!.verdict_now).toBe('MAYBE');
    expect(d.unknown_codes.map((u) => u.code)).toEqual(['HOLD', 'MAYBE']);
  });

  it('지금 인사이트보다 나중의 실패만 보이고, 진행 중이면 그 요청과 자료 수', () => {
    const env = envOf();
    env.data.request = { ...env.data.request, state: 'FAILED', requested_at: '2026-11-02T00:10:00.000000Z', failure: { code: 'REPORT_CHECK_FAILED', detail: 'AI_CHECK_FAILED: 검사 뒤 빈 칸 bear_case' } };
    expect(failedInsight(parseAiInsight(env).data)?.failure?.code).toBe('REPORT_CHECK_FAILED');
    env.data.request.requested_at = '2026-11-01T23:00:00.000000Z';
    expect(failedInsight(parseAiInsight(env).data)).toBeNull();
    const writing = envOf();
    writing.data.request = { ...writing.data.request, state: 'WRITING', completed_at: null, again: true, facts_count: 171 };
    const d = parseAiInsight(writing).data;
    expect(activeRequest(d)?.state).toBe('WRITING');
    expect(d.request).toMatchObject({ again: true, facts_count: 171 });
  });
});

describe('인사이트 요청 함수', () => {
  it('조회 주소 — 시장 · 종목, 인코딩', () => {
    expect(insightPath('US', 'BRK/B')).toBe('/api/v1/instrument/insight?market=US&symbol=BRK%2FB');
  });

  it('요청은 POST + JSON + X-Desk-Token, 본문은 {market, symbol, again} 만', async () => {
    const seen: { url: string; init: RequestInit }[] = [];
    vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
      seen.push({ url, init });
      return new Response(JSON.stringify(doneFixture), { status: 202, headers: { 'Content-Type': 'application/json' } });
    });
    const got = await requestAiInsight('KR', '000660', 'desk-token-fixture', true);
    expect(seen).toHaveLength(1);
    expect(seen[0].url).toBe('/api/v1/instrument/insight');
    expect(seen[0].init.method).toBe('POST');
    expect(seen[0].init.headers).toEqual({ 'Content-Type': 'application/json', 'X-Desk-Token': 'desk-token-fixture' });
    expect(JSON.parse(String(seen[0].init.body))).toEqual({ market: 'KR', symbol: '000660', again: true });
    expect(got.ok).toBe(true);
  });

  it('한도 거절은 다시 보내지 않고 서버 코드 · 문장 그대로', async () => {
    let calls = 0;
    vi.stubGlobal('fetch', async () => {
      calls++;
      return new Response(JSON.stringify({ error_code: 'REPORT_BUDGET_EXHAUSTED', error: '이번 달(2026-11 KST) AI 사용 $200.10 가 한도 $200.00 에 닿음 — 남은 한도 $0.00' }), { status: 429 });
    });
    const got = await requestAiInsight('KR', '000660', 't', false);
    expect(calls).toBe(1);
    expect(got.ok).toBe(false);
    if (!got.ok) {
      expect(got.error.code).toBe('REPORT_BUDGET_EXHAUSTED');
      expect(got.error.message).toContain('남은 한도 $0.00');
    }
  });
});
