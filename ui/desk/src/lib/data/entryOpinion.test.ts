/** `ui.entry_opinion.v1`(FIX-1025 E15) — 가드 · 요청 함수 · 실패/예산 표시의 서버 값 그대로. */
import { afterEach, describe, expect, it, vi } from 'vitest';
import doneFixture from './__fixtures__/entry_opinion_done.json';
import {
  activeRequest,
  budgetLine,
  failedOpinion,
  opinionPath,
  parseEntryOpinion,
  reportBlocker,
  requestEntryOpinion,
} from './companyReport';
import { ContractError } from './guard';

const envOf = (fixture: unknown): Record<string, any> => structuredClone(fixture) as Record<string, any>;

afterEach(() => vi.unstubAllGlobals());

describe('ui.entry_opinion.v1', () => {
  it('조언 있음 — 판단·결론·까닭·조심할 점은 서버 문장 그대로, 막는 까닭·진행 없음', () => {
    const d = parseEntryOpinion(envOf(doneFixture)).data;
    expect(d.opinion).toMatchObject({ verdict: 'WAIT', reasons: ['눌림이 지지 구간에 닿기 전', '거래량이 아직 늘지 않음'], cost_usd: 0.42 });
    expect(d.opinion!.cautions).toHaveLength(1);
    expect(reportBlocker(d)).toBeNull();
    expect(activeRequest(d)).toBeNull();
    expect(failedOpinion(d)).toBeNull();
    expect(budgetLine(d.budget).text).toBe('이번 달 남은 AI 예산 $196.59 · 5회 사용');
    expect(d.unknown_codes).toEqual([]);
  });

  it('조언이 없으면 사유가 있어야 한다', () => {
    const env = envOf(doneFixture);
    env.data.opinion = null;
    expect(() => parseEntryOpinion(env)).toThrow(ContractError);
    env.data.opinion_blank_reason = '이 종목의 AI 진입 조언이 아직 없음';
    expect(parseEntryOpinion(env).data.opinion).toBeNull();
  });

  it('모르는 판단은 원문 그대로 두고 어휘 밖 값으로 센다', () => {
    const env = envOf(doneFixture);
    env.data.opinion.verdict = 'MAYBE';
    const d = parseEntryOpinion(env).data;
    expect(d.opinion!.verdict).toBe('MAYBE');
    expect(d.unknown_codes).toHaveLength(1);
  });

  it('이번 달 한도에 닿음 — 막는 까닭 = 예산(남은 한도 문장), 단추 없음', () => {
    const env = envOf(doneFixture);
    env.data.budget = { ...env.data.budget, spent_usd: 200.1, remaining_usd: 0, status: 'EXHAUSTED' };
    const b = reportBlocker(parseEntryOpinion(env).data)!;
    expect(b.action).toBeNull();
    expect(typeof b.reason !== 'string' && b.reason.code).toBe('REPORT_BUDGET_EXHAUSTED');
    expect(typeof b.reason !== 'string' && b.reason.detail).toContain('남은 한도 $0.00');
  });

  it('지금 조언보다 나중의 실패만 보인다', () => {
    const env = envOf(doneFixture);
    env.data.request = { ...env.data.request, state: 'FAILED', requested_at: '2026-10-25T07:00:00.000000Z', failure: { code: 'REPORT_OUTPUT_INVALID', detail: 'x' } };
    expect(failedOpinion(parseEntryOpinion(env).data)?.state).toBe('FAILED');
    env.data.request.requested_at = '2026-10-25T06:00:00.000000Z';
    expect(failedOpinion(parseEntryOpinion(env).data)).toBeNull();
  });
});

describe('조언 요청 함수', () => {
  it('조회 주소 — 시장·종목, 인코딩', () => {
    expect(opinionPath('US', 'BRK/B')).toBe('/api/v1/instrument/opinion?market=US&symbol=BRK%2FB');
  });

  it('요청은 POST + JSON + X-Desk-Token, 본문은 {market, symbol} 만', async () => {
    const seen: { url: string; init: RequestInit }[] = [];
    vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
      seen.push({ url, init });
      return new Response(JSON.stringify(doneFixture), { status: 202, headers: { 'Content-Type': 'application/json' } });
    });
    const got = await requestEntryOpinion('KR', '005930', 'desk-token-fixture');
    expect(seen).toHaveLength(1);
    expect(seen[0].url).toBe('/api/v1/instrument/opinion');
    expect(seen[0].init.method).toBe('POST');
    expect(seen[0].init.headers).toEqual({ 'Content-Type': 'application/json', 'X-Desk-Token': 'desk-token-fixture' });
    expect(JSON.parse(String(seen[0].init.body))).toEqual({ market: 'KR', symbol: '005930' });
    expect(got.ok).toBe(true);
  });

  it('한도 거절은 다시 보내지 않고 서버 코드·문장 그대로', async () => {
    let calls = 0;
    vi.stubGlobal('fetch', async () => {
      calls++;
      return new Response(JSON.stringify({ error_code: 'REPORT_BUDGET_EXHAUSTED', error: '이번 달(2026-10 KST) AI 사용 $200.10 가 한도 $200.00 에 닿음 — 남은 한도 $0.00' }), { status: 429 });
    });
    const got = await requestEntryOpinion('KR', '005930', 't');
    expect(calls).toBe(1);
    expect(got.ok).toBe(false);
    if (!got.ok) {
      expect(got.error.code).toBe('REPORT_BUDGET_EXHAUSTED');
      expect(got.error.message).toContain('남은 한도 $0.00');
    }
  });
});
