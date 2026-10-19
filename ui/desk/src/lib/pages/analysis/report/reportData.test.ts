/**
 * 절 값(G15 '지금 값', `ui.company_report_data.v1`) — 절 몫 고르기 · 표 나누기 · 추적기(같은 틱의 절은 한 요청, 종목이 바뀌면 지난 응답 무시,
 * 실패는 서버 문장 그대로 · [다시 시도]). 응답은 8f 예시 문서(report-layout .3)를 `data_route` 모양으로 싼 것.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';
import krDoc from '../../../data/__fixtures__/company_report.example.kr.json';
import { parseCompanyReportData } from '../../../data/companyReport';
import { LAYOUT_REVISION } from '../../../data/companyReportLayout';
import { ONE_SHOT_RETRIES } from '../../../data/protocol';
import { ReportDataTracker, sectionValues } from './reportData.svelte';
import { partsEmpty, tableParts } from './sectionTables';

interface Bundle {
  name: string;
  as_of: string;
  builder_revision: string;
  bundle_id: string;
  inputs: { id: string }[];
  evidence: { id: string }[];
  tables: { id: string; section: string; inputs: string[]; rows: { cells: Record<string, unknown>[] }[] }[];
}
const KR = krDoc as unknown as { market: string; symbol: string; bundle: Bundle };

/** `surface_http::company_report::data_route` 의 응답 — 물은 절의 표 · 그 표가 인용한 근거 · 읽은 입력. */
function answer(sections: string[]) {
  const b = KR.bundle;
  const tables = b.tables.filter((t) => sections.includes(t.section));
  const cited = new Set(tables.flatMap((t) => t.rows.flatMap((r) => r.cells.flatMap((c) => (typeof c.evidence_id === 'string' ? [c.evidence_id] : [])))));
  const reads = new Set(tables.flatMap((t) => t.inputs));
  return {
    schema: 'ui.company_report_data.v1',
    snapshot_id: '7d1e0f9a2b3c4d5e',
    generated_at: '2026-10-14T06:10:00.000000Z',
    source: { kind: 'LEGACY_IMPORT', files: [] },
    data: {
      schema: 'ui.company_report_data.v1',
      market: KR.market,
      symbol: KR.symbol,
      name: b.name,
      as_of: b.as_of,
      sections,
      layout_revision: LAYOUT_REVISION,
      builder_revision: b.builder_revision,
      data_id: b.bundle_id,
      inputs: structuredClone(b.inputs.filter((i) => reads.has(i.id))),
      evidence: structuredClone(b.evidence.filter((e) => cited.has(e.id))),
      tables: structuredClone(tables),
      context: [],
      disclosure_digest: sections.includes('risks') ? { total: 2, digested: 1, pending: 1 } : null,
    },
  };
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('절 몫 · 표 나누기', () => {
  it('절의 표만 · 그 표가 읽는 입력만 · 요지 상태는 리스크 절만 · 밸류에이션은 배수의 기준 표가 맨 앞', () => {
    const data = parseCompanyReportData(answer(['valuation', 'risks'])).data;
    const val = sectionValues(data, 'valuation');
    expect(val.tableIds.every((id) => data.tables.get(id)?.section === 'valuation')).toBe(true);
    const reads = new Set(val.tableIds.flatMap((id) => data.tables.get(id)!.inputs));
    expect(val.inputs.every((i) => reads.has(i.id))).toBe(true);
    expect(val.digest).toBeNull();
    expect(sectionValues(data, 'risks').digest).toMatchObject({ total: 2, digested: 1, pending: 1, cause: null });
    const parts = tableParts('valuation', [...val.tableIds].reverse(), val.tables, val.inputs, []);
    expect(parts.drawn.map((t) => t.id)).toEqual(['valuation_basis', 'rim_sensitivity', 'dcf_sensitivity', 'valuation_methods', 'peers', 'multiples']);
    // 리스크 절: 만들지 못한 표(위험 요인)는 원인 줄, 그 원인을 말한 입력은 다시 쓰지 않는다.
    const risks = sectionValues(data, 'risks');
    const rp = tableParts('risks', risks.tableIds, risks.tables, risks.inputs, []);
    expect(rp.drawn.map((t) => t.id)).toEqual(['risk_disclosures']);
    expect(rp.gaps.map((g) => g.code)).toEqual(['RISK_FACTORS_NOT_FETCHED']);
    expect(rp.missingInputs.some((i) => i.cause?.code === 'RISK_FACTORS_NOT_FETCHED')).toBe(false);
    // 라이브가 그리는 표는 빠진다.
    const live = tableParts('valuation', val.tableIds, val.tables, val.inputs, val.tableIds);
    expect(live.drawn).toEqual([]);
    expect(live.gaps).toEqual([]);
    expect(live.lost).toEqual([]);
  });

  it('응답에 없는 표는 결함 줄 · 그릴 것이 없으면 빈 몫', () => {
    const data = parseCompanyReportData(answer(['valuation'])).data;
    const parts = tableParts('valuation', ['valuation_basis', 'no_such_table'], data.tables, [], []);
    expect(parts.lost).toEqual(['no_such_table']);
    expect(partsEmpty(tableParts('valuation', [], data.tables, [], []))).toBe(true);
  });
});

describe('ReportDataTracker', () => {
  const okFetch = (seen: string[]) =>
    vi.stubGlobal('fetch', async (url: string) => {
      seen.push(url);
      const asked = new URL(url, 'http://desk').searchParams.get('section')!.split(',');
      return new Response(JSON.stringify(answer(asked)), { status: 200, headers: { 'Content-Type': 'application/json' } });
    });

  it('같은 틱에 필요해진 절은 한 요청 · 받은 절은 다시 묻지 않음', async () => {
    const seen: string[] = [];
    okFetch(seen);
    const t = new ReportDataTracker();
    t.need('KR', '005930', 'valuation');
    t.need('KR', '005930', 'risks');
    expect(t.slot('KR', '005930', 'valuation')?.status).toBe('loading');
    await vi.waitFor(() => expect(t.slot('KR', '005930', 'risks')?.status).toBe('ready'));
    expect(seen).toEqual(['/api/v1/instrument/report-data?market=KR&symbol=005930&section=valuation%2Crisks']);
    expect(t.slot('KR', '005930', 'valuation')?.status).toBe('ready');
    t.need('KR', '005930', 'valuation');
    expect(seen).toHaveLength(1);
    expect(t.slot('KR', '000660', 'valuation')).toBeNull();
  });

  it('새 세대로 다시 받는 동안 · 실패해도 값을 지우지 않는다(갱신 표지만) · 성공하면 바꿔 끼움', async () => {
    let fail = false;
    let calls = 0;
    vi.stubGlobal('fetch', async (url: string) => {
      calls++;
      if (fail) return new Response(JSON.stringify({ error_code: 'BAD_INPUT', error: '절 이름이 계약 밖' }), { status: 422 });
      const asked = new URL(url, 'http://desk').searchParams.get('section')!.split(',');
      return new Response(JSON.stringify(answer(asked)), { status: 200, headers: { 'Content-Type': 'application/json' } });
    });
    const t = new ReportDataTracker();
    t.need('KR', '005930', 'valuation');
    t.need('KR', '005930', 'risks');
    // 첫 부름이 `need` 보다 먼저여도 값이 오면 다시 그려진다(상태를 먼저 읽는 slot — 반응 의존).
    await vi.waitFor(() => expect(t.slot('KR', '005930', 'valuation')?.status).toBe('ready'));
    const first = t.slot('KR', '005930', 'valuation');
    const data = first?.status === 'ready' ? first.data : null;

    await vi.waitFor(() => expect(t.slot('KR', '005930', 'risks')?.status).toBe('ready'));
    fail = true;
    // 보이는 절(밸류에이션)만 값을 둔 채 다시 받고, 안 보이는 절(리스크)은 비워 탭이 열릴 때 새로.
    t.refresh('KR', '005930', ['valuation']);
    expect(t.slot('KR', '005930', 'risks')).toBeNull();
    const during = t.slot('KR', '005930', 'valuation');
    expect(during?.status).toBe('ready');
    expect(during?.status === 'ready' && during.data).toBe(data);
    expect(during?.status === 'ready' && typeof during.refreshing).toBe('number');
    await vi.waitFor(() => {
      const s2 = t.slot('KR', '005930', 'valuation');
      expect(s2?.status === 'ready' && s2.refreshError?.code).toBe('BAD_INPUT');
    });
    const after = t.slot('KR', '005930', 'valuation');
    expect(after?.status === 'ready' && after.data).toBe(data);

    fail = false;
    t.retry('KR', '005930', 'valuation');
    await vi.waitFor(() => {
      const s3 = t.slot('KR', '005930', 'valuation');
      expect(s3?.status === 'ready' && !s3.refreshError && !s3.refreshing && s3.data !== data).toBe(true);
    });
    expect(calls).toBe(3);
  });

  it('종목이 바뀌면 지난 종목의 진행 중 응답은 버린다', async () => {
    const seen: string[] = [];
    okFetch(seen);
    const t = new ReportDataTracker();
    t.need('KR', '005930', 'valuation');
    t.need('KR', '000660', 'valuation');
    await vi.waitFor(() => expect(t.slot('KR', '000660', 'valuation')?.status).toBe('ready'));
    expect(t.slot('KR', '005930', 'valuation')).toBeNull();
  });

  it('실패는 서버 코드·문장 그대로(GET 자동 재시도 뒤) · [다시 시도]가 다시 묻는다', async () => {
    // http.ts: GET 은 5xx 를 ONE_SHOT_RETRIES 번 지수 백오프(1 s · 2 s, ±20 %)로 다시 묻고 그 뒤 실패를 그대로 — 시계를 앞당겨 기다린다.
    vi.useFakeTimers();
    try {
      let calls = 0;
      vi.stubGlobal('fetch', async () => {
        calls++;
        return new Response(JSON.stringify({ error_code: 'REPORT_DATA_UNAVAILABLE', error: '분석 lake 를 읽지 못함' }), { status: 503 });
      });
      const t = new ReportDataTracker();
      t.need('KR', '005930', 'calendar');
      await vi.advanceTimersByTimeAsync(5_000);
      expect(calls).toBe(1 + ONE_SHOT_RETRIES);
      const slot = t.slot('KR', '005930', 'calendar');
      expect(slot?.status).toBe('failed');
      expect(slot?.status === 'failed' && slot.error.code).toBe('REPORT_DATA_UNAVAILABLE');
      expect(slot?.status === 'failed' && slot.error.message).toBe('분석 lake 를 읽지 못함');
      t.retry('KR', '005930', 'calendar');
      await vi.advanceTimersByTimeAsync(5_000);
      expect(calls).toBe(2 * (1 + ONE_SHOT_RETRIES));
    } finally {
      vi.useRealTimers();
    }
  });
});
