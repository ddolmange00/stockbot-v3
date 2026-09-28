/**
 * 종목분석 생성 요청(§19.1) — Rust 생산자 골든(`rust/stock-host/tests/fixtures/analysis_request/golden/*.json`,
 * surface_analysis_request.rs 가 실제 서버로 만든 `data`·`files`)을 §14 봉투에 싸서 가드·화면 한 줄·자동 요청 판단에 통과시킨다.
 */
import { describe, expect, it } from 'vitest';
import done from '../../../../../../rust/stock-host/tests/fixtures/analysis_request/golden/analysis_request_done.json';
import failed from '../../../../../../rust/stock-host/tests/fixtures/analysis_request/golden/analysis_request_failed.json';
import missing from '../../../../../../rust/stock-host/tests/fixtures/analysis_request/golden/analysis_request_missing.json';
import queued from '../../../../../../rust/stock-host/tests/fixtures/analysis_request/golden/analysis_request_queued.json';
import silent from '../../../../../../rust/stock-host/tests/fixtures/analysis_request/golden/analysis_request_worker_silent.json';
import { ANALYSIS_REQUEST_SCHEMA, parseAnalysisRequest, type AnalysisRequestData } from '../../data/analysisRequest';
import { ContractError } from '../../data/guard';
import { requestActive, requestLine, shouldAutoRequest } from './request';

function envelope(golden: { data: unknown; files: unknown }): unknown {
  return {
    schema: ANALYSIS_REQUEST_SCHEMA,
    snapshot_id: '0123456789abcdef',
    generated_at: '2026-09-26T00:00:00Z',
    source: { kind: 'LEGACY_IMPORT', files: golden.files },
    data: golden.data,
  };
}

const parse = (golden: { data: unknown; files: unknown }): AnalysisRequestData => parseAnalysisRequest(envelope(golden)).data;
/** 2026-09-26 12:00 KST — 골든의 시각(09:00 KST)과 같은 날. */
const NOW = Date.parse('2026-09-26T03:00:00Z');

describe('ui.analysis_request.v1', () => {
  it('분석이 없는 종목: 서버가 새 분석이 필요하다고 하고 요청 전이면 저절로 한 번 요청한다', () => {
    const d = parse(missing);
    expect(d.stored.status).toBe('MISSING');
    expect(d.request).toBeNull();
    expect(d.csrf_token).toBe('<token>');
    expect(shouldAutoRequest(d, false)).toBe(true);
    // 같은 세션에서 이미 요청한 종목은 다시 보내지 않는다.
    expect(shouldAutoRequest(d, true)).toBe(false);
    expect(requestLine(d, null, NOW)).toEqual({ kind: 'none' });
  });

  it('대기 중: "분석 생성 중 · 대기 N번째" 한 줄, 다시 요청하지 않고 따라간다', () => {
    const d = parse(queued);
    expect(d.answer).toBeNull(); // GET — CREATED/MERGED only on the POST answer
    expect(requestActive(d)).toBe(true);
    expect(shouldAutoRequest(d, false)).toBe(false);
    expect(requestLine(d, null, NOW)).toEqual({ kind: 'progress', text: '분석 생성 중 · 대기 1번째', note: null, since: d.request!.requested_at ? Date.parse(d.request!.requested_at) : null });
  });

  it('처리 작업이 확인되지 않으면 대기 줄에 서버 사유를 붙인다', () => {
    const d = parse(queued);
    const w = parse(silent).worker;
    expect(w.silent).toBe(true);
    const line = requestLine({ ...d, worker: w }, null, NOW);
    expect(line.kind === 'progress' && line.note).toBe(w.blank_reason);
  });

  it('진행 중: "분석 생성 중 · 시작 hh:mm"(KST)', () => {
    const d = parse(queued);
    const running: AnalysisRequestData = {
      ...d,
      request: { ...d.request!, state: 'RUNNING', queue_position: null, started_at: '2026-09-26T00:32:00.000000Z' },
    };
    expect(requestLine(running, null, NOW)).toEqual({ kind: 'progress', text: '분석 생성 중 · 시작 09:32', note: null, since: Date.parse('2026-09-26T00:32:00.000000Z') });
    // 다른 날이면 날짜까지.
    expect(requestLine(running, null, Date.parse('2026-09-28T03:00:00Z'))).toMatchObject({ text: '분석 생성 중 · 시작 09.26 09:32' });
  });

  it('실패: 사유 한 줄 + [다시 요청], 저절로 다시 보내지는 않는다', () => {
    const d = parse(failed);
    expect(d.request?.state).toBe('FAILED');
    expect(shouldAutoRequest(d, false)).toBe(false);
    expect(requestLine(d, null, NOW)).toEqual({
      kind: 'failed',
      text: '분석 생성 실패 — 원천 조회·저장 중 멈춤(HTTPStatusError)',
      retry: true,
    });
  });

  it('끝남: 새 분석이 있으면 한 줄도 없다(페이지가 분석을 다시 받는다)', () => {
    const d = parse(done);
    expect(d.request?.state).toBe('DONE');
    expect(d.stored).toMatchObject({ status: 'FRESH', needs_request: false });
    expect(requestActive(d)).toBe(false);
    expect(shouldAutoRequest(d, false)).toBe(false);
    expect(requestLine(d, null, NOW)).toEqual({ kind: 'none' });
  });

  it('보낸 요청이 거절되면 서버 문장 그대로 + [다시 요청]', () => {
    const d = parse(missing);
    expect(requestLine(d, '분석 요청은 60초에 12번까지 — 잠시 뒤 다시', NOW)).toEqual({
      kind: 'failed',
      text: '분석 요청 실패 — 분석 요청은 60초에 12번까지 — 잠시 뒤 다시',
      retry: true,
    });
  });

  it('요청할 수 없는 종목은 사유 없이 통과하지 않는다 · 대기인데 순번이 없으면 계약 불일치', () => {
    const bad = structuredClone(missing) as { data: Record<string, unknown>; files: unknown };
    bad.data.requestable = false;
    expect(() => parseAnalysisRequest(envelope(bad))).toThrow(ContractError);
    const noPosition = structuredClone(queued) as { data: { request: Record<string, unknown> }; files: unknown };
    noPosition.data.request.queue_position = null;
    expect(() => parseAnalysisRequest(envelope(noPosition))).toThrow(ContractError);
  });
});
