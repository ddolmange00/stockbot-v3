/**
 * 기업 리포트 조회 모델 가드(`ui.company_report.v1`, plan/impl/COMPANY-REPORT.md §6) — 입력은 리포트 소유자(8f)의 합성 예시 문서
 * (`rust/stock-analysis/tests/fixtures/report/company_report.example.{kr,us}.json` @ 4a2568319 report-layout .3, 그대로 옮김)를 서버 라우트
 * (`surface_http::company_report::report_value`)와 같은 모양으로 싸서(표·근거를 id 지도로, 근거는 서버가 고르는 칸만, 사용량은 합계)
 * 넣는다. 리포트가 없는 상태들(요청 전 · 작성기 한 번도 안 돎 · 대기 · 실패)은 라우트 문구 그대로 손으로 쓴 봉투다.
 * 검사하는 것: 가드가 받아들이는지 · null 을 0 으로 바꾸지 않는지 · 어휘 밖 값을 원문 그대로 두고 모으는지 · 항목 결함이 리포트를
 * 숨기지 않는지 · 필수 칸이 없거나 형이 틀리면 거부하는지 · 배치(`report_layout.v1`)와 예시 문서의 표가 맞는지.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';
import krDoc from './__fixtures__/company_report.example.kr.json';
import usDoc from './__fixtures__/company_report.example.us.json';
import failedFixture from './__fixtures__/company_report_failed.json';
import neverRanFixture from './__fixtures__/company_report_never_ran.json';
import noneFixture from './__fixtures__/company_report_none.json';
import runningFixture from './__fixtures__/company_report_running.json';
import {
  activeRequest,
  checkFailed,
  failedRequest,
  orderTables,
  parseCompanyReport,
  parseCompanyReportData,
  parseInputState,
  parseReportEvidence,
  parseReportTable,
  reportBlocker,
  reportDataPath,
  reportPath,
  requestReport,
  sectionOf,
  sentenceGroups,
  stanceSplit,
  valuesTables,
  type UnknownCode,
} from './companyReport';
import { LAYOUT_REVISION, cellKindOf, layoutTable, numericKind, periodColumn, renderOf, reportLayout, unitFits } from './companyReportLayout';
import { ContractError } from './guard';
import { causeView, digestLine, evidenceLabel, reasonParts, reportSay, statedParts, textParts } from '../glossary-report';

// ─────────────────────────────── 예시 문서 → 조회 모델 봉투 ───────────────────────────────

interface DocCause {
  code: string;
  detail: string;
}
interface DocSentence {
  index: number;
  role: string;
  horizon: string | null;
  stance?: string | null;
  kind: string;
  text: string;
  evidence_ids: string[];
  needs: string | null;
  check: { code: string; details: string[] };
  rewritten: boolean;
}
interface DocSection {
  id: string;
  title: string;
  inputs: { id: string; status: string; cause: DocCause | null }[];
  tables: string[];
  sentences: DocSentence[];
}
type DocCell = { evidence_id: string } | { blank: DocCause };
interface DocTable {
  id: string;
  section: string;
  title: string;
  inputs: string[];
  columns: { id: string; label: string }[];
  rows: { id: string; label: string; cells: DocCell[] }[];
  note: string | null;
  blank?: DocCause;
}
interface DocEvidence {
  id: string;
  input: string;
  label: string;
  value: number | string;
  decimals?: number | null;
  display: string;
  unit: string;
  grade: string;
  source: string;
  source_url: string | null;
  available_at: string;
}
interface DocCall {
  input_tokens: number;
  output_tokens: number;
  cache_read_input_tokens: number;
  fallback_from?: string;
  cost_note?: string;
}
interface Doc {
  report_id: string;
  market: 'KR' | 'US';
  symbol: string;
  as_of: string;
  created_at: string;
  model: string;
  prompt_revision: string;
  sections: DocSection[];
  check: { status: string; sentences: number; passed: number; failed: number; rewritten: number; codes: Record<string, number> };
  usage: { calls: DocCall[]; cost_usd: number };
  bundle: {
    market: string;
    name: string;
    as_of: string;
    builder_revision: string;
    bundle_id: string;
    evidence: (DocEvidence & { value: number | string; decimals?: number | null })[];
    tables: DocTable[];
    inputs: { id: string; status: string; cause: DocCause | null }[];
  };
}
interface DeskReport {
  report_id: string;
  as_of: string;
  created_at: string;
  model: string;
  prompt_revision: string;
  refresh: { status: string; reasons: { kind: string; id: string | number | null; title: string; available_at: string }[] };
  check: Doc['check'];
  usage: Record<string, number | string[]>;
  sections: DocSection[];
  tables: Record<string, DocTable>;
  evidence: Record<string, Omit<DocEvidence, 'id'>>;
}
interface DeskData {
  market: string;
  symbol: string;
  requestable: boolean;
  blank_reason: string | null;
  csrf_token: string | null;
  engine: { status: string; model: string | null; checked_at: string | null; cause: DocCause | null };
  budget: Record<string, unknown>;
  request: Record<string, unknown> | null;
  worker: { checked_at: string | null; silent: boolean; rss_mb: number | null; blank_reason: string | null };
  report: DeskReport | null;
  revisions: Record<string, unknown>[];
  answer: string | null;
  limits: Record<string, number> | null;
}
interface DeskEnvelope {
  schema: string;
  snapshot_id: string;
  generated_at: string;
  source: unknown;
  data: DeskData;
}

const KR = krDoc as unknown as Doc;
const US = usDoc as unknown as Doc;

/** 라우트 `report_value` 와 같은 모양: 표·근거는 id 지도, 근거는 서버가 고르는 8칸만, 사용량은 호출 합계. */
function deskReport(doc: Doc): DeskReport {
  const calls = doc.usage.calls;
  const sum = (k: 'input_tokens' | 'output_tokens' | 'cache_read_input_tokens') => calls.reduce((a, c) => a + c[k], 0);
  return {
    report_id: doc.report_id,
    as_of: doc.as_of,
    created_at: doc.created_at,
    model: doc.model,
    prompt_revision: doc.prompt_revision,
    refresh: { status: 'CURRENT', reasons: [] },
    check: structuredClone(doc.check),
    usage: {
      cost_usd: doc.usage.cost_usd,
      input_tokens: sum('input_tokens'),
      output_tokens: sum('output_tokens'),
      cache_read_input_tokens: sum('cache_read_input_tokens'),
      calls: calls.length,
      fallback_calls: calls.filter((c) => c.fallback_from !== undefined).length,
      cost_notes: calls.flatMap((c) => (c.cost_note ? [c.cost_note] : [])),
    },
    sections: structuredClone(doc.sections),
    tables: Object.fromEntries(doc.bundle.tables.map((t) => [t.id, structuredClone(t)])),
    evidence: Object.fromEntries(
      doc.bundle.evidence.map((e) => [
        e.id,
        {
          // surface_http::company_report report_value 그대로(8f 9aeeafdfb — value · decimals 추가).
          label: e.label,
          value: e.value,
          decimals: e.decimals ?? null,
          display: e.display,
          unit: e.unit,
          grade: e.grade,
          source: e.source,
          source_url: e.source_url,
          available_at: e.available_at,
          input: e.input,
        },
      ]),
    ),
  };
}

const envOf = (fixture: unknown): DeskEnvelope => structuredClone(fixture) as DeskEnvelope;

/** 리포트가 있는 봉투 — 요청 전 봉투(none)에 예시 문서를 싣고, 마지막 요청은 그 리포트를 만든 DONE. */
function withReport(doc: Doc): DeskEnvelope {
  const env = envOf(noneFixture);
  env.data.market = doc.market;
  env.data.symbol = doc.symbol;
  env.data.blank_reason = null;
  env.data.report = deskReport(doc);
  env.data.revisions = [{ report_id: doc.report_id, as_of: doc.as_of, model: doc.model, check_status: doc.check.status, created_at: doc.created_at }];
  env.data.request = {
    request_id: 'desk-report-0a1b2c3d',
    state: 'DONE',
    stage_started_at: '2026-10-14T06:01:10.000000Z',
    requested_at: '2026-10-14T05:58:00.000000Z',
    started_at: '2026-10-14T05:58:02.000000Z',
    completed_at: doc.created_at,
    queue_position: null,
    reused: false,
    failure: null,
  };
  return env;
}

const report = (env: DeskEnvelope): DeskReport => {
  if (env.data.report === null) throw new Error('fixture without report');
  return env.data.report;
};

afterEach(() => {
  vi.unstubAllGlobals();
});

// ─────────────────────────────── 배치 ───────────────────────────────

describe('report_layout.v1 (데스크 사본)', () => {
  it('판 이름이 데스크가 아는 판이고, 표 36개를 읽는다', () => {
    const { layout, error } = reportLayout();
    expect(error).toBeNull();
    expect(layout?.revision).toBe(LAYOUT_REVISION);
    expect(layout?.tables.size).toBe(37); // + fund_holders(US, N-PORT — 8f eb54f9d90, 판 .2)
    expect(layout?.sections.map((s) => s.id)).toEqual(KR.sections.map((s) => s.id));
  });

  it('예시 문서의 표는 그 시장의 배치 표 전부, 배치 순서 그대로(KR 은 flows 만, US 는 institutional_holders · fund_holders 만)', () => {
    const { layout } = reportLayout();
    for (const doc of [KR, US]) {
      const want = [...(layout?.tables.values() ?? [])].filter((t) => t.markets === 'BOTH' || t.markets === doc.market).map((t) => t.id);
      expect(doc.bundle.tables.map((t) => t.id)).toEqual(want);
    }
    expect(KR.bundle.tables.some((t) => t.id === 'flows')).toBe(true);
    expect(KR.bundle.tables.some((t) => t.id === 'institutional_holders')).toBe(false);
    expect(US.bundle.tables.some((t) => t.id === 'institutional_holders')).toBe(true);
    expect(US.bundle.tables.some((t) => t.id === 'flows')).toBe(false);
    expect(US.bundle.tables.some((t) => t.id === 'fund_holders')).toBe(true);
    expect(KR.bundle.tables.some((t) => t.id === 'fund_holders')).toBe(false);
  });

  it('그리기 종류는 배치의 것, 배치 밖 표는 모양으로 고르고 known=false', () => {
    const cols = (ids: string[]) => ids.map((id) => ({ id }));
    expect(renderOf('cover_fair_value', [], [])).toEqual({ render: 'SCENARIO', known: true });
    expect(renderOf('earnings_annual', [], []).render).toBe('PERIOD_GRID');
    expect(renderOf('dcf_sensitivity', [], []).render).toBe('MATRIX');
    expect(renderOf('profile', [], []).render).toBe('STATS');
    expect(renderOf('risk_disclosures', [], []).render).toBe('LIST');
    expect(renderOf('new_grid', cols(['c-1', 'c0', 'c+1']), [{ id: 'r0' }])).toEqual({ render: 'MATRIX', known: false });
    expect(renderOf('new_periods', cols(['2024A', '2025A', '2026E']), []).render).toBe('PERIOD_GRID');
    expect(renderOf('new_stats', cols(['value']), []).render).toBe('STATS');
    expect(renderOf('new_list', cols(['title', 'date']), []).render).toBe('LIST');
  });

  it('칸 종류 = 열 → 행 → 표', () => {
    expect(cellKindOf('multiples', 'per', 'percentile')).toBe('pct');
    expect(cellKindOf('multiples', 'per', 'current')).toBe('multiple');
    expect(cellKindOf('dcf_sensitivity', 'r0', 'c0')).toBe('per_share');
    expect(cellKindOf('earnings_annual', 'eps', '2026E')).toBe('per_share');
    expect(cellKindOf('nope', 'a', 'b')).toBeNull();
    // 공시 분류 칸(report-layout .4) — 글 근거, 글 정렬.
    expect(cellKindOf('risk_disclosures', '', 'category')).toBe('disclosure_category');
    expect(unitFits('disclosure_category', 'text', 'KR')).toBe(true);
    expect(numericKind('disclosure_category', 'text')).toBe(false);
    expect(unitFits('money', 'KRW', 'KR')).toBe(true);
    expect(unitFits('money', 'KRW', 'US')).toBe(false);
    expect(unitFits('pp', 'pp', 'KR')).toBe(true);
    expect(layoutTable('peers')?.rows).toMatchObject({ shape: 'KEYED', key: 'ticker', max: 11 });
  });

  it('기간 열 문법(layout::period_column)', () => {
    expect(periodColumn('2025A')).toEqual({ estimate: false });
    expect(periodColumn('2026E')).toEqual({ estimate: true });
    expect(periodColumn('2025Q3')).toEqual({ estimate: false });
    expect(periodColumn('2026Q1E')).toEqual({ estimate: true });
    expect(periodColumn('FY2025')).toBeNull();
    expect(periodColumn('2025Q5')).toBeNull();
  });
});

// ─────────────────────────────── 리포트 있음 ───────────────────────────────

describe('ui.company_report.v1 — 예시 문서(KR: R2/R3 입력 결측, US: 거의 채움)', () => {
  it('KR — 절 10개(계약 순서) · 표 35 · 문장 16 · 근거 430, 결함·어휘 밖 값 없음', () => {
    const d = parseCompanyReport(withReport(KR)).data;
    const r = d.report!;
    expect(r.sections.map((s) => s.id)).toEqual(['cover', 'earnings', 'statements', 'business', 'valuation', 'shareholder', 'dilution', 'market', 'calendar', 'risks']);
    expect(r.tables.size).toBe(35);
    expect(r.sections.reduce((n, s) => n + s.sentences.length, 0)).toBe(16);
    expect(r.evidence.size).toBe(430);
    expect(d.defects).toEqual([]);
    expect(d.unknown_codes).toEqual([]);
    expect(r.refresh.status).toBe('CURRENT');
    expect(r.check).toMatchObject({ status: 'PASS', sentences: 16, passed: 16, failed: 0 });
  });

  it('KR — 빌더가 만들지 못한 표 13개는 원인을 들고 오고, 기간 표는 열 0 · 칸 0 행으로 와도 받는다', () => {
    const r = parseCompanyReport(withReport(KR)).data.report!;
    const blank = [...r.tables.values()].filter((t) => t.blank !== null).map((t) => t.id);
    expect(blank).toEqual([
      'income_statement',
      'balance_sheet',
      'cash_flow',
      'earnings_quality',
      'segments',
      'relations',
      'major_holders',
      'insider_trades',
      'overhang',
      'convertibles',
      'equity_issues',
      'lockups',
      'risk_factors',
    ]);
    const income = r.tables.get('income_statement')!;
    expect(income.columns).toEqual([]);
    expect(income.rows.every((row) => row.cells.length === 0)).toBe(true);
    expect(income.blank?.code).toBe('STATEMENTS_NOT_PRODUCED');
    // 고정 행 표의 빈칸은 행마다 원인(overhang) — 0 이 아니라 원인.
    const overhang = r.tables.get('overhang')!;
    expect(overhang.rows.flatMap((row) => row.cells).every((c) => c.blank?.code === 'DILUTION_NOT_PRODUCED')).toBe(true);
    // 입력 결측은 원인과 함께(절의 입력).
    const statements = sectionOf(r, 'statements')!;
    expect(statements.inputs.find((i) => i.id === 'statements')).toMatchObject({ status: 'MISSING', cause: { code: 'STATEMENTS_NOT_PRODUCED' } });
  });

  it('KR — 표지 의견은 기간마다 하나씩 관점과 함께, 핵심 포인트 3', () => {
    const r = parseCompanyReport(withReport(KR)).data.report!;
    const g = sentenceGroups(sectionOf(r, 'cover')!);
    expect(g.views.map((s) => [s.horizon, s.stance])).toEqual([
      ['SHORT', 'NEUTRAL'],
      ['MID', 'POSITIVE'],
      ['LONG', 'POSITIVE'],
    ]);
    expect(g.points).toHaveLength(3);
    expect(g.body).toEqual([]);
    // 관점 말로 시작하는 문장은 표지로 떼고 나머지만(글자는 바꾸지 않음).
    const first = g.views[0];
    expect(first.text.startsWith('관망 — ')).toBe(true);
    expect(stanceSplit(first.text, reportSay('stance', first.stance!).text)).toBe(first.text.slice('관망 — '.length));
    expect(stanceSplit('매수 관점 아님', '관망')).toBe('매수 관점 아님');
  });

  it('KR — 확인 불가 문장은 필요한 자료와 함께, 숫자 근거 없이', () => {
    const r = parseCompanyReport(withReport(KR)).data.report!;
    const na = r.sections.flatMap((s) => s.sentences).filter((s) => s.kind === 'UNAVAILABLE');
    expect(na).toHaveLength(3);
    expect(na.every((s) => s.needs !== null && s.text.startsWith('확인 불가'))).toBe(true);
  });

  it('문장·표 칸이 인용한 근거는 모두 근거 지도에 있다(KR · US)', () => {
    for (const doc of [KR, US]) {
      const r = parseCompanyReport(withReport(doc)).data.report!;
      const cited = [
        ...r.sections.flatMap((s) => s.sentences.flatMap((x) => x.evidence_ids)),
        ...[...r.tables.values()].flatMap((t) => t.rows.flatMap((row) => row.cells.flatMap((c) => (c.evidence_id === null ? [] : [c.evidence_id])))),
      ];
      expect(cited.length).toBeGreaterThan(100);
      expect(cited.filter((id) => !r.evidence.has(id))).toEqual([]);
    }
  });

  it('US — 표 36(13F · N-PORT 칸 있음, 수급 없음) · 문장 15 · 빈 표 6, 근거 단위는 칸 종류에 맞는다', () => {
    const d = parseCompanyReport(withReport(US)).data;
    const r = d.report!;
    expect(d.market).toBe('US');
    expect(r.tables.size).toBe(36); // + fund_holders(28b60040e, 판 .2 — 수집 전이라 빈 표)
    expect(r.sections.reduce((n, s) => n + s.sentences.length, 0)).toBe(15);
    expect([...r.tables.values()].filter((t) => t.blank !== null).map((t) => t.id)).toEqual(['fund_holders', 'overhang', 'convertibles', 'equity_issues', 'lockups', 'risk_factors']);
    expect(r.tables.get('institutional_holders')?.rows.length).toBe(3);
    const misfits: string[] = [];
    for (const t of r.tables.values()) {
      for (const row of t.rows) {
        row.cells.forEach((c, i) => {
          if (c.evidence_id === null) return;
          const k = cellKindOf(t.id, row.id, t.columns[i].id);
          const e = r.evidence.get(c.evidence_id)!;
          if (k !== null && !unitFits(k, e.unit, 'US')) misfits.push(`${t.id}.${row.id}.${t.columns[i].id}`);
        });
      }
    }
    expect(misfits).toEqual([]);
  });

  it('검증 실패 문장 · 갱신 가능(사유 2건, 날짜만 · 오프셋 시각) · C 등급 인용 문장 — 숨기지 않고 그대로', () => {
    const env = withReport(KR);
    const rep = report(env);
    const body = rep.sections.find((s) => s.id === 'earnings')!.sentences[0];
    body.check = { code: 'NUMBER_MISMATCH', details: ['문장의 12.0% ↔ 근거 11.0%(허용 ±0.05)'] };
    body.rewritten = true;
    rep.check = { ...rep.check, status: 'PARTIAL', passed: 15, failed: 1, rewritten: 1, codes: { PASS: 15, NUMBER_MISMATCH: 1 } };
    rep.refresh = {
      status: 'REFRESHABLE',
      reasons: [
        { kind: 'EARNINGS', id: '20261015000777', title: '연결재무제표기준영업(잠정)실적(공정공시)', available_at: '2026-10-15' },
        { kind: 'DISCLOSURE', id: null, title: '단일판매·공급계약체결', available_at: '2026-10-15T16:20:00+09:00' },
      ],
    };
    // C 등급(이해관계 출처) 근거와 그것만 인용한 문장 — 인용 문형이 없으면 ATTRIBUTION.
    rep.evidence['NEWS-SHORT-REPORT'] = {
      label: '공매도 리서치 주장',
      value: '회계 처리 의혹 제기',
      display: '회계 처리 의혹 제기',
      unit: 'text',
      grade: 'C',
      source: '공매도 리서치 보고서(허용 목록 언론 인용)',
      source_url: 'https://example.com/short-report',
      available_at: '2026-10-13T09:00:00.000000Z',
      input: 'news',
    };
    const risks = rep.sections.find((s) => s.id === 'risks')!;
    risks.sentences.push({
      index: 9,
      role: 'BODY',
      horizon: null,
      stance: null,
      kind: 'OPINION',
      text: '회계 처리에 의혹이 있다.',
      evidence_ids: ['NEWS-SHORT-REPORT'],
      needs: null,
      check: { code: 'ATTRIBUTION', details: ['C 등급 근거만 인용 — "…에 따르면" 문형 없음'] },
      rewritten: true,
    });
    const d = parseCompanyReport(env).data;
    const r = d.report!;
    const failed = r.sections.flatMap((s) => s.sentences).filter(checkFailed);
    expect(failed.map((s) => s.check.code)).toEqual(['NUMBER_MISMATCH', 'ATTRIBUTION']);
    expect(failed.every((s) => s.rewritten)).toBe(true);
    expect(r.check.status).toBe('PARTIAL');
    expect(r.refresh.status).toBe('REFRESHABLE');
    expect(r.refresh.reasons.map((x) => [x.kind, x.id, x.available_at])).toEqual([
      ['EARNINGS', '20261015000777', '2026-10-15'],
      ['DISCLOSURE', null, '2026-10-15T16:20:00+09:00'],
    ]);
    expect(r.evidence.get('NEWS-SHORT-REPORT')).toMatchObject({ grade: 'C', source_url: 'https://example.com/short-report' });
    expect(d.unknown_codes).toEqual([]);
  });

  it('어휘 밖 값은 원문 그대로 두고 경로와 함께 모은다(기본값으로 바꾸지 않음)', () => {
    const env = withReport(KR);
    const cover = report(env).sections[0];
    cover.sentences[0].stance = 'BULLISH';
    cover.sentences[1].role = 'SUMMARY';
    report(env).evidence['Q-CLOSE'].grade = 'L';
    env.data.engine.status = 'RATE_LIMITED_BY_ORG';
    const d = parseCompanyReport(env).data;
    expect(d.report!.sections[0].sentences[0].stance).toBe('BULLISH');
    expect(d.report!.sections[0].sentences[1].role).toBe('SUMMARY');
    expect(d.report!.evidence.get('Q-CLOSE')?.grade).toBe('L');
    expect(d.engine.status).toBe('RATE_LIMITED_BY_ORG');
    // 읽는 순서(리포트 → 엔진)대로 모인다.
    expect(d.unknown_codes.map((u) => [u.vocabulary, u.code])).toEqual([
      ['stance', 'BULLISH'],
      ['role', 'SUMMARY'],
      ['grade', 'L'],
      ['engine', 'RATE_LIMITED_BY_ORG'],
    ]);
    // 모르는 역할의 문장은 본문 쪽에 남는다(숨기지 않음).
    expect(sentenceGroups(d.report!.sections[0]).body.map((s) => s.role)).toEqual(['SUMMARY']);
  });

  it('근거·표 하나의 형식 결함은 그 항목만 빼고 결함으로 남긴다(리포트는 보인다)', () => {
    const env = withReport(KR);
    (report(env).evidence['Q-CLOSE'] as unknown as Record<string, unknown>).display = 71300;
    (report(env).tables['peers'] as unknown as Record<string, unknown>).rows = 'none';
    const d = parseCompanyReport(env).data;
    expect(d.report!.evidence.has('Q-CLOSE')).toBe(false);
    expect(d.report!.tables.has('peers')).toBe(false);
    expect(d.report!.tables.size).toBe(34);
    expect(d.defects.map((x) => x.id)).toEqual(['peers', 'Q-CLOSE']);
  });

  it('배치 계약 전 문서(문장에 stance 키 없음)도 받는다 — 관점 없음(null)', () => {
    const env = withReport(KR);
    for (const s of report(env).sections[0].sentences) delete s.stance;
    const r = parseCompanyReport(env).data.report!;
    expect(r.sections[0].sentences.every((s) => s.stance === null)).toBe(true);
  });
});

// ─────────────────────────────── 리포트 없음 · 진행 · 실패 ───────────────────────────────

describe('ui.company_report.v1 — 리포트 없는 상태', () => {
  it('요청 전 — REPORT_NONE + 요청 가능, 막는 까닭 없음, 예산은 서버 값 그대로', () => {
    const d = parseCompanyReport(envOf(noneFixture)).data;
    expect(d.report).toBeNull();
    expect(d.requestable).toBe(true);
    expect(reasonParts(d.blank_reason!).code).toBe('REPORT_NONE');
    expect(d.csrf_token).toBe('desk-token-fixture');
    expect(reportBlocker(d)).toBeNull();
    expect(activeRequest(d)).toBeNull();
    expect(failedRequest(d)).toBeNull();
    expect(d.budget).toMatchObject({ monthly_cap_usd: 200, request_cap_usd: 10, spent_usd: 1.23, remaining_usd: 198.77, calls_month: 3, status: 'OK' });
  });

  it('작성기가 한 번도 돌지 않음 — 상한·남은 예산·모델은 null 그대로(0 아님), 막는 까닭 = 작성기 + [다시 확인]', () => {
    const d = parseCompanyReport(envOf(neverRanFixture)).data;
    expect(d.engine).toMatchObject({ status: 'UNKNOWN_YET', model: null, checked_at: null, cause: { code: 'REPORT_WORKER_NEVER_RAN' } });
    expect(d.budget.monthly_cap_usd).toBeNull();
    expect(d.budget.remaining_usd).toBeNull();
    expect(d.budget.price_revision).toBeNull();
    expect(d.worker).toMatchObject({ silent: true, checked_at: null, rss_mb: null });
    const b = reportBlocker(d)!;
    expect(b.action).toBe('recheck');
    expect(causeView(b.reason)).toMatchObject({ text: '리포트 작성기가 아직 한 번도 돌지 않음', known: true });
  });

  it('대기 중 — 순번 2, POST 응답의 CREATED', () => {
    const d = parseCompanyReport(envOf(runningFixture)).data;
    const r = activeRequest(d)!;
    expect(r.state).toBe('QUEUED');
    expect(r.queue_position).toBe(2);
    expect(d.answer).toBe('CREATED');
  });

  it('실패 — 원인 코드와 세부, 리포트가 없으니 보일 실패', () => {
    const d = parseCompanyReport(envOf(failedFixture)).data;
    const r = failedRequest(d)!;
    expect(r.failure).toEqual({ code: 'REPORT_OUTPUT_TRUNCATED', detail: 'stop_reason = max_tokens — 사고 포함 출력이 64,000 토큰 한도에서 잘림' });
    expect(causeView(r.failure!).text).toBe('출력이 길이 한도에서 잘림');
    expect(activeRequest(d)).toBeNull();
  });

  it('실패가 지금 리포트보다 먼저면 보이지 않는다', () => {
    const env = withReport(KR);
    env.data.request = { ...(failedFixture.data.request as Record<string, unknown>), requested_at: '2026-10-14T05:00:00.000000Z' };
    expect(failedRequest(parseCompanyReport(env).data)).toBeNull();
    env.data.request = { ...(failedFixture.data.request as Record<string, unknown>), requested_at: '2026-10-14T07:00:00.000000Z' };
    expect(failedRequest(parseCompanyReport(env).data)?.failure?.code).toBe('REPORT_OUTPUT_TRUNCATED');
  });

  it('막는 까닭 — 엔진 키 없음은 [다시 시도](요청 때에만 키를 다시 확인), 예산 소진은 단추 없음', () => {
    const env = envOf(noneFixture);
    env.data.engine = { status: 'NOT_CONFIGURED', model: 'claude-sonnet-5-5', checked_at: '2026-10-14T06:04:30.000000Z', cause: { code: 'REPORT_ENGINE_NOT_CONFIGURED', detail: 'env/llm.env 없음' } };
    let b = reportBlocker(parseCompanyReport(env).data)!;
    expect(b.action).toBe('ask');
    expect(causeView(b.reason).text).toBe('리포트 엔진 키가 설정되지 않음');
    // 인증 실패도 워커의 `CODE: 세부` 그대로(8f 9aeeafdfb — 96e49cfee 가 옛 우회를 걷음).
    env.data.engine = { status: 'AUTH_FAILED', model: 'claude-sonnet-5-5', checked_at: null, cause: { code: 'REPORT_ENGINE_AUTH_FAILED', detail: '키가 거부됨 (sk-ant-api03)' } };
    b = reportBlocker(parseCompanyReport(env).data)!;
    expect(b.reason).toEqual({ code: 'REPORT_ENGINE_AUTH_FAILED', detail: '키가 거부됨 (sk-ant-api03)' });
    env.data.engine = { status: 'CONFIGURED', model: 'claude-sonnet-5-5', checked_at: null, cause: null };
    env.data.budget = { ...env.data.budget, spent_usd: 200.2, remaining_usd: 0, status: 'EXHAUSTED' };
    b = reportBlocker(parseCompanyReport(env).data)!;
    expect(b.action).toBeNull();
    expect(causeView(b.reason).text).toBe('AI 예산 한도에 닿음');
  });
});

// ─────────────────────────────── 거부 ───────────────────────────────

describe('ui.company_report.v1 — 계약 위반은 거부', () => {
  const rejects = (mutate: (env: DeskEnvelope) => void) => {
    const env = withReport(KR);
    mutate(env);
    return () => parseCompanyReport(env);
  };

  it('필수 칸이 없으면', () => {
    expect(rejects((e) => delete (e.data as unknown as Record<string, unknown>).budget)).toThrow(ContractError);
    expect(rejects((e) => delete (e.data.worker as unknown as Record<string, unknown>).silent)).toThrow(ContractError);
    expect(rejects((e) => delete (report(e).sections[2] as unknown as Record<string, unknown>).inputs)).toThrow(ContractError);
  });

  it('형이 틀리면', () => {
    expect(rejects((e) => ((report(e).sections[0].sentences[0] as unknown as Record<string, unknown>).text = 5))).toThrow(ContractError);
    expect(rejects((e) => ((e.data.budget as Record<string, unknown>).spent_usd = '1.23'))).toThrow(ContractError);
    expect(rejects((e) => ((report(e) as unknown as Record<string, unknown>).created_at = '2026-10-14 06:01'))).toThrow(ContractError);
    expect(rejects((e) => ((report(e).sections[0].sentences[0] as unknown as Record<string, unknown>).evidence_ids = 'Q-CLOSE'))).toThrow(ContractError);
  });

  it('닫힌 값(시장·스키마)이 어휘 밖이면', () => {
    expect(rejects((e) => (e.data.market = 'JP'))).toThrow(ContractError);
    expect(rejects((e) => (e.schema = 'ui.company_report.v2'))).toThrow(ContractError);
  });

  it('서버 규칙과 어긋나면 — 사유 없는 공백·갱신 가능 사유 0·순번 없는 대기·원인 없는 실패·원인 없는 결측 입력', () => {
    expect(
      rejects((e) => {
        e.data.report = null;
        e.data.blank_reason = null;
      }),
    ).toThrow(ContractError);
    expect(rejects((e) => (report(e).refresh = { status: 'REFRESHABLE', reasons: [] }))).toThrow(ContractError);
    expect(rejects((e) => (e.data.request = { ...(runningFixture.data.request as Record<string, unknown>), queue_position: null }))).toThrow(ContractError);
    expect(rejects((e) => (e.data.request = { ...(failedFixture.data.request as Record<string, unknown>), failure: null }))).toThrow(ContractError);
    expect(rejects((e) => (report(e).sections[2].inputs.find((i) => i.id === 'statements')!.cause = null))).toThrow(ContractError);
    expect(rejects((e) => (e.data.worker = { checked_at: null, silent: true, rss_mb: null, blank_reason: null }))).toThrow(ContractError);
  });

  it('표 칸이 근거도 빈칸도 아니면 그 표만 결함', () => {
    const env = withReport(KR);
    report(env).tables['profile'].rows[0].cells[0] = { value: 1 } as unknown as DocCell;
    const d = parseCompanyReport(env).data;
    expect(d.report!.tables.has('profile')).toBe(false);
    expect(d.defects.map((x) => x.id)).toEqual(['profile']);
  });
});

// ─────────────────────────────── 요청 ───────────────────────────────

describe('요청 함수', () => {
  it('조회 주소 — 시장·종목(·판) 순서 고정, 인코딩', () => {
    expect(reportPath('KR', '005930')).toBe('/api/v1/instrument/report?market=KR&symbol=005930');
    expect(reportPath('US', 'BRK/B', 'ab'.repeat(32))).toBe(`/api/v1/instrument/report?market=US&symbol=BRK%2FB&report_id=${'ab'.repeat(32)}`);
  });

  it('요청은 POST + JSON + X-Desk-Token, 본문은 {market, symbol} 만, 응답은 같은 모델(202 CREATED)', async () => {
    const seen: { url: string; init: RequestInit }[] = [];
    vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
      seen.push({ url, init });
      return new Response(JSON.stringify(runningFixture), { status: 202, headers: { 'Content-Type': 'application/json' } });
    });
    const got = await requestReport('KR', '005930', 'desk-token-fixture');
    expect(seen).toHaveLength(1);
    expect(seen[0].url).toBe('/api/v1/instrument/report');
    expect(seen[0].init.method).toBe('POST');
    expect(seen[0].init.headers).toEqual({ 'Content-Type': 'application/json', 'X-Desk-Token': 'desk-token-fixture' });
    expect(JSON.parse(String(seen[0].init.body))).toEqual({ market: 'KR', symbol: '005930' });
    expect(got.ok && got.status).toBe(202);
    expect(got.ok && got.value.data.answer).toBe('CREATED');
  });

  it('거절은 저절로 다시 보내지 않고 서버 코드·문장 그대로', async () => {
    let calls = 0;
    vi.stubGlobal('fetch', async () => {
      calls++;
      return new Response(JSON.stringify({ error_code: 'QUEUE_FULL', error: '기다리는 리포트 요청이 30건 — 앞의 요청이 끝난 뒤 다시' }), { status: 429 });
    });
    const got = await requestReport('KR', '005930', 't');
    expect(calls).toBe(1);
    expect(got.ok).toBe(false);
    if (!got.ok) {
      expect(got.error.code).toBe('QUEUE_FULL');
      expect(reportSay('cause', got.error.code).known).toBe(true);
    }
  });
});

// ─────────────────────────────── 화면 말 ───────────────────────────────

describe('glossary-report', () => {
  it('예시 문서의 모든 원인 코드(표·칸·입력)와 검사 코드 8개는 한국어가 있다', () => {
    const codes = new Set<string>();
    for (const doc of [KR, US]) {
      for (const t of doc.bundle.tables) {
        if (t.blank) codes.add(t.blank.code);
        for (const row of t.rows) for (const c of row.cells) if ('blank' in c) codes.add(c.blank.code);
      }
      for (const i of doc.bundle.inputs) if (i.cause) codes.add(i.cause.code);
    }
    expect([...codes].filter((c) => !reportSay('cause', c).known)).toEqual([]);
    for (const c of ['PASS', 'EVIDENCE_MISSING', 'EVIDENCE_UNREGISTERED', 'NUMBER_UNITLESS', 'NUMBER_UNSOURCED', 'NUMBER_MISMATCH', 'ATTRIBUTION', 'UNAVAILABLE_WITH_NUMBER']) {
      expect(reportSay('check', c).known, c).toBe(true);
      expect(reportSay('checkShort', c).known, c).toBe(true);
    }
  });

  it('모르는 코드는 원문 그대로 known=false', () => {
    expect(reportSay('cause', 'SOMETHING_NEW')).toEqual({ text: 'SOMETHING_NEW', code: 'SOMETHING_NEW', known: false });
    expect(causeView({ code: 'SOMETHING_NEW', detail: '새 원인' })).toMatchObject({ text: 'SOMETHING_NEW', known: false });
  });

  it('사유 문장 `CODE — 설명` 은 코드와 설명으로, 코드 없는 문장은 그대로', () => {
    expect(reasonParts('REPORT_WORKER_SILENT — 리포트 워커가 120초 넘게 응답 없음')).toEqual({ code: 'REPORT_WORKER_SILENT', detail: '리포트 워커가 120초 넘게 응답 없음' });
    expect(reasonParts('market·symbol 이 맞지 않음')).toEqual({ code: null, detail: 'market·symbol 이 맞지 않음' });
    expect(causeView('REPORT_NONE — 이 종목(KR 005930)의 리포트가 아직 없음')).toMatchObject({ text: '아직 리포트 없음', known: true });
  });

  it('공시 사실 근거 — 라벨 뒤에 발견 분류의 말(해소 · 부정 문장 표시), 모르는 분류는 원문 · 분류 없는 근거는 라벨 그대로', () => {
    expect(evidenceLabel({ label: '공시 사실', finding_category: 'going_concern' }).text).toBe('공시 사실 · 계속기업 불확실성');
    expect(evidenceLabel({ label: '공시 사실', finding_category: 'going_concern_resolved' }).text).toBe('공시 사실 · 계속기업 불확실성 — 해소 · 부정 문장');
    expect(evidenceLabel({ label: '공시 사실', finding_category: 'brand_new_rule' }).category).toMatchObject({ text: 'brand_new_rule', known: false });
    expect(evidenceLabel({ label: '매출액', finding_category: null })).toEqual({ text: '매출액', category: null });
    expect(evidenceLabel({ label: '매출액' }).text).toBe('매출액');
  });

  it('글 칸의 코드 조각만 옮긴다 — 공시 분류 · 셋업 표기 · 글 속 코드(괄호 설명은 툴팁) · 밑줄 없는 대문자 낱말은 그대로', () => {
    expect(textParts('major_contract', 'category')).toEqual([{ text: '단일판매 · 공급계약', code: 'major_contract', known: true, note: null }]);
    expect(textParts('PULLBACK_RECLAIM · D1 · SWING_CORE').map((p) => [p.text, p.known])).toEqual([
      ['PULLBACK_RECLAIM', false],
      [' · ', true],
      ['일봉', true],
      [' · ', true],
      ['SWING_CORE', false],
    ]);
    expect(textParts('요지 대기 — LLM_PAUSED (개발 중 로컬 모델 정지)')).toEqual([
      { text: '요지 대기 — ', code: null, known: true, note: null },
      { text: '개발 중 로컬 모델 정지', code: 'LLM_PAUSED', known: true, note: '개발 중 로컬 모델 정지' },
    ]);
    expect(textParts('KOSPI')).toEqual([{ text: 'KOSPI', code: null, known: true, note: null }]);
    expect(textParts('C2_EMA21_PULLBACK')[0]).toMatchObject({ text: '21일 지수선 눌림', known: true });
  });

  it('원문 인용의 공시 값 표시(⟦ ⟧)만 따로 — 괄호는 그리지 않는다(8f 0bb7a934e)', () => {
    expect(statedParts('고객 — “Apple accounted for ⟦22%⟧ of net revenue”')).toEqual([
      { text: '고객 — “Apple accounted for ', stated: false },
      { text: '22%', stated: true },
      { text: ' of net revenue”', stated: false },
    ]);
    expect(statedParts('고객 (표: 주요 매출처)')).toEqual([{ text: '고객 (표: 주요 매출처)', stated: false }]);
    expect(statedParts('')).toEqual([{ text: '', stated: false }]);
  });
});

// ─────────────────────────────── 절 값 조회 모델 ───────────────────────────────

/**
 * `ui.company_report_data.v1` 봉투(라우트 전 — 설계 §G15 를 묶음 모양으로): 요청한 절의 표(배열, 묶음 그대로) · 그 표가 인용한 근거
 * (묶음 근거 그대로, 원값·자릿수 포함) · 그 표가 읽는 입력 상태 + as_of · layout_revision · builder_revision.
 */
function valuesEnvelope(doc: Doc, sections: string[]): { data: Record<string, unknown> } & Record<string, unknown> {
  const tables = doc.bundle.tables.filter((t) => sections.includes(t.section));
  const cited = new Set(tables.flatMap((t) => t.rows.flatMap((r) => r.cells.flatMap((c) => ('evidence_id' in c ? [c.evidence_id] : [])))));
  const reads = new Set(tables.flatMap((t) => t.inputs));
  return {
    schema: 'ui.company_report_data.v1',
    snapshot_id: '7d1e0f9a2b3c4d5e',
    generated_at: '2026-10-14T06:10:00.000000Z',
    source: { kind: 'LEGACY_IMPORT', files: [] },
    // `surface_http::company_report::data_route` 의 `data` 그대로(8f f90e60e45 · 290a12a0d) — 요지 상태는 리스크 절을 물었을 때만.
    data: {
      schema: 'ui.company_report_data.v1',
      market: doc.market,
      symbol: doc.symbol,
      name: doc.bundle.name,
      as_of: doc.bundle.as_of,
      sections,
      layout_revision: LAYOUT_REVISION,
      builder_revision: doc.bundle.builder_revision,
      data_id: doc.bundle.bundle_id,
      inputs: structuredClone(doc.bundle.inputs.filter((i) => reads.has(i.id))),
      evidence: structuredClone(doc.bundle.evidence.filter((e) => cited.has(e.id))),
      tables: structuredClone(tables),
      context: [],
      disclosure_digest: sections.includes('risks')
        ? { total: 2, digested: 1, pending: 1, cause: { code: 'DIGEST_PAUSED', detail: '공시 요지 작업(로컬 모델) 정지 — 2026-10-05부터 · 개발 기간 로컬 LLM 정지(정민님 10-05)' } }
        : null,
    },
  };
}

describe('ui.company_report_data.v1 — 절 값(리포트 없이, 같은 표 모양)', () => {
  it('요청한 절의 표·근거·입력을 리포트와 같은 가드로 읽고, 밸류에이션은 배수의 기준 표가 맨 앞', () => {
    const d = parseCompanyReportData(valuesEnvelope(KR, ['valuation', 'risks'])).data;
    expect(d.sections).toEqual(['valuation', 'risks']);
    expect([...d.tables.keys()]).toEqual([
      'valuation_basis',
      'multiples',
      'peers',
      'valuation_methods',
      'dcf_sensitivity',
      'rim_sensitivity',
      'risk_factors',
      'risk_disclosures',
    ]);
    expect(valuesTables(d, 'valuation')[0].id).toBe('valuation_basis');
    expect(valuesTables(d, 'risks').map((t) => t.id)).toEqual(['risk_factors', 'risk_disclosures']);
    expect(d.defects).toEqual([]);
    expect(d.unknown_codes).toEqual([]);
    const cited = [...d.tables.values()].flatMap((t) => t.rows.flatMap((r) => r.cells.flatMap((c) => (c.evidence_id === null ? [] : [c.evidence_id]))));
    expect(cited.filter((id) => !d.evidence.has(id))).toEqual([]);
    expect(d.inputs.find((i) => i.id === 'risk_factors')).toMatchObject({ status: 'MISSING', cause: { code: 'RISK_FACTORS_NOT_FETCHED' } });
    expect(d.tables.get('risk_factors')?.blank?.code).toBe('RISK_FACTORS_NOT_FETCHED');
  });

  it('공시 절 머리 한 줄 — 수는 서버 값, 정지 원인은 한국어 + 시작 시각, 사유는 툴팁', () => {
    const d = parseCompanyReportData(valuesEnvelope(KR, ['risks'])).data;
    expect(d.disclosure_digest).toMatchObject({ total: 2, digested: 1, pending: 1, cause: { code: 'DIGEST_PAUSED' } });
    const line = digestLine(d.disclosure_digest!);
    expect(line.text).toBe('공시 2건 · 요지 1건 · 대기 1건 — 공시 요지 작업 정지');
    expect(line.tip).toContain('2026-10-05부터 · 개발 기간 로컬 LLM 정지');
    // 원인이 없으면 생산자가 cause 키를 쓰지 않는다.
    const running = valuesEnvelope(KR, ['risks']);
    delete (running.data.disclosure_digest as Record<string, unknown>).cause;
    expect(parseCompanyReportData(running).data.disclosure_digest?.cause).toBeNull();
    expect(digestLine({ total: 3, digested: 3, pending: 0, cause: null })).toEqual({ text: '공시 3건 · 요지 3건', tip: null, known: true });
    for (const code of ['DIGEST_PRODUCER_IDLE', 'DIGEST_LLM_UNAVAILABLE', 'DIGEST_PAUSED']) expect(reportSay('cause', code).known, code).toBe(true);
  });

  it('리스크 절이 아니면 요지 상태 null · 표·근거는 배열만(id 지도는 리포트 라우트의 꼴 — 이 조회에선 계약 위반)', () => {
    const env = valuesEnvelope(US, ['shareholder']);
    const d = parseCompanyReportData(env).data;
    expect(d.sections).toEqual(['shareholder']);
    expect(d.name).toBe(US.bundle.name);
    expect([...d.tables.keys()]).toEqual(['dividends', 'major_holders', 'insider_trades', 'institutional_holders', 'fund_holders']);
    expect(d.disclosure_digest).toBeNull();
    env.data.tables = Object.fromEntries((env.data.tables as DocTable[]).map((t) => [t.id, t]));
    expect(() => parseCompanyReportData(env)).toThrow(ContractError);
  });

  it('배치 판이 데스크 사본과 다르면 어휘 밖 값으로 알린다(표는 그대로) · 같은 근거 id 가 두 번이면 그 항목만 결함', () => {
    const env = valuesEnvelope(KR, ['cover']);
    env.data.layout_revision = 'report-layout.2026-10-20.1';
    const ev = env.data.evidence as DocEvidence[];
    ev.push(structuredClone(ev[0]));
    const d = parseCompanyReportData(env).data;
    expect(d.unknown_codes).toEqual([{ path: '$.data.layout_revision', vocabulary: 'layoutRevision', code: 'report-layout.2026-10-20.1' }]);
    expect(d.tables.size).toBe(3);
    expect(d.defects.map((x) => x.id)).toEqual([ev[0].id]);
  });

  it('필수 칸이 없거나 형이 틀리면 거부', () => {
    const missing = valuesEnvelope(KR, ['market']);
    delete missing.data.as_of;
    expect(() => parseCompanyReportData(missing)).toThrow(ContractError);
    const wrong = valuesEnvelope(KR, ['market']);
    wrong.data.inputs = { flows: 'OK' };
    expect(() => parseCompanyReportData(wrong)).toThrow(ContractError);
  });

  it('주소 — 절은 쉼표로, 빈 목록이면 절 칸 없음', () => {
    expect(reportDataPath('KR', '005930', ['valuation', 'risks'])).toBe('/api/v1/instrument/report-data?market=KR&symbol=005930&section=valuation%2Crisks');
    expect(reportDataPath('US', 'NVDA', [])).toBe('/api/v1/instrument/report-data?market=US&symbol=NVDA');
  });

  it('표·근거·입력 가드는 따로도 쓴다(라이브 구획이 리포트 문서 없이)', () => {
    const t = parseReportTable(structuredClone(KR.bundle.tables.find((x) => x.id === 'cover_fair_value')), '$.t');
    expect(t.columns.map((c) => c.id)).toEqual(['bear', 'base', 'bull']);
    const sink: UnknownCode[] = [];
    const e = parseReportEvidence({ ...KR.bundle.evidence[0], grade: 'Z' }, '$.e', sink);
    expect(e.display).toBe('71,300원');
    expect(sink).toEqual([{ path: '$.e.grade', vocabulary: 'grade', code: 'Z' }]);
    expect(parseInputState({ id: 'flows', status: 'OK', cause: null }, '$.i')).toEqual({ id: 'flows', status: 'OK', cause: null });
    expect(() => parseInputState({ id: 'flows', status: 'MISSING', cause: null }, '$.i')).toThrow(ContractError);
    expect(orderTables('valuation', ['multiples', 'valuation_basis', 'peers'])).toEqual(['valuation_basis', 'multiples', 'peers']);
    expect(orderTables('earnings', ['a', 'b'])).toEqual(['a', 'b']);
  });
});
