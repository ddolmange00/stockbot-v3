import { describe, expect, it } from 'vitest';
import fixture from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/company_research_history.json';
import { assertResearchHistoryRequest, parseResearchHistory } from './researchHistory';
import { instrumentPath, parseInstrument } from './instrument';

describe('원 판본 이력 · 실제 Rust 보존/조회 봉투', () => {
  it('원 SHA와 정확한 ns·페이지 분모·두 원 조건을 서로 섞지 않고 소비한다', () => {
    const index = parseResearchHistory(fixture.index), one = parseResearchHistory(fixture.page_one);
    expect(index.data.records).toHaveLength(2);
    expect(one.data.shown + one.data.remaining + one.data.skipped).toBe(one.data.total);
    expect(one.data.nextOffset).toBe(1);
    const selected = parseInstrument('researchHistory', fixture.selected);
    expect(selected.schema).toBe('ui.company_research_history.v1');
    const a = parseResearchHistory(fixture.selected), b = parseResearchHistory(fixture.selected_other);
    expect(a.data.selected?.record.sha).not.toBe(b.data.selected?.record.sha);
    expect(a.data.selected?.macro.matchesCurrent).toBeNull();
    expect(a.data.selected?.macro.review?.inputHash).not.toBe(b.data.selected?.macro.review?.inputHash);
    expect(a.data.selected?.record.captureNs).toBe(fixture.selected.data.selected.record.archived_at_ns);
    expect(a.data.selected?.advice).not.toHaveProperty('fact_sheet');
    expect(a.data.selected?.publicDocument).toBe(fixture.selected.data.selected.public_document);
    assertResearchHistoryRequest(a, { market: 'US', symbol: 'FIX', revision: a.data.requestedRevision! });
  });
  it('URL는 종목·판본·캡처 clock·페이지를 별도 주소로 유지한다', () => {
    const sha = fixture.selected.data.requested_revision;
    expect(instrumentPath({ kind: 'researchHistory', market: 'US', symbol: 'FIX', revision: sha, asOfNs: '1790932800000000000', offset: 100 }))
      .toBe(`/api/v1/instrument/research/history?market=US&symbol=FIX&revision=${sha}&as_of_ns=1790932800000000000&offset=100`);
  });
  it('요청과 다른 시장·종목·SHA·시점·페이지 응답을 거절한다', () => {
    const wire = parseResearchHistory(fixture.selected);
    for (const req of [
      { market: 'KR', symbol: 'FIX', revision: wire.data.requestedRevision! },
      { market: 'US', symbol: 'OTHER', revision: wire.data.requestedRevision! },
      { market: 'US', symbol: 'FIX', revision: '0'.repeat(64) },
      { market: 'US', symbol: 'FIX', revision: wire.data.requestedRevision!, offset: 1 },
      { market: 'US', symbol: 'FIX', revision: wire.data.requestedRevision!, asOfNs: '0' },
    ]) expect(() => assertResearchHistoryRequest(wire, req)).toThrow();
  });
  it('선택 근거·권한·미래 clock·비공개 사실·게시 확정·공개 원문 불일치를 정상화하지 않는다', () => {
    const source = fixture.selected;
    const bad = [
      (o: any) => { o.data.selected.record.document_sha256 = '0'.repeat(64); },
      (o: any) => { o.data.selected.advice.source_analysis_id = 'foreign'; },
      (o: any) => { o.data.selected.advice.eligible_for_live = true; },
      (o: any) => { o.data.selected.advice.fact_sheet = {}; },
      (o: any) => { o.data.selected.advice.knowledge_input_receipt = {}; },
      (o: any) => { o.data.selected.macro_review.matches_current_deep_analysis = true; },
      (o: any) => { o.data.publication_status = 'PUBLISHED'; },
      (o: any) => { o.data.selected.public_document = '{}'; },
      // 원문 칸 그대로 + SB-52 빈 사유 추가만 허용 — 바뀐 값·빠진 칸·사유 아닌 추가 칸은 원문이 아니다.
      (o: any) => { o.data.selected.advice.horizon_decision_scores.decision_cutoff = '2026-01-01T00:00:00Z'; },
      (o: any) => { delete o.data.selected.advice.horizon_decision_scores.daily_basis; },
      (o: any) => { o.data.selected.advice.horizon_decision_scores.extra_note = 'x'; },
      (o: any) => { o.data.as_of_ns = '0'; },
      (o: any) => { o.data.selected.record.archived_at_ns = 1790932800000000000; },
      (o: any) => { o.data.records[0].archived_at_ns = '9223372036854775808'; },
      (o: any) => { o.data.next_offset = 1; },
      (o: any) => { o.data.records[1] = structuredClone(o.data.records[0]); },
    ];
    for (const mutate of bad) {
      const raw = structuredClone(source); mutate(raw);
      expect(() => parseResearchHistory(raw)).toThrow();
    }
  });
});
