/** Preserved research, never a current recommendation or a publication receipt. */
import { boolOrNull, fail, has, jsonObjectOrNull, list, num, obj, oneOf, parseEnvelope, str, time, type Envelope, type JsonObject } from './guard';
import { parseCompanyMacroReview, type CompanyMacroReview } from './companyMacroReview';

export const RESEARCH_HISTORY_SCHEMA = 'ui.company_research_history.v1';
export const CAPTURE_SCOPE = 'ARCHIVER_CAPTURE_CLOCK_NOT_COMMIT_OR_PUBLICATION_AVAILABILITY';
export interface ResearchRecord {
  sha: string; analysisId: string; revision: string; cutoff: string; captureMode: 'GENERATED_BEFORE_PUBLICATION' | 'LATEST_BEFORE_REPLACEMENT'; captureNs: string;
}
export interface ResearchHistoryData {
  market: 'KR' | 'US'; symbol: string; records: ResearchRecord[];
  total: number; shown: number; offset: number; skipped: number; remaining: number; nextOffset: number | null;
  requestedRevision: string | null; asOfNs: string | null;
  selected: { record: ResearchRecord; advice: JsonObject; macro: CompanyMacroReview; publicDocument: string } | null;
}
export type ResearchHistoryEnvelope = Envelope<typeof RESEARCH_HISTORY_SCHEMA, ResearchHistoryData>;

function hash(v: unknown, p: string): string {
  const value = str(v, p);
  if (!/^[0-9a-f]{64}$/.test(value)) fail(p, '원문 SHA-256', v);
  return value;
}
function ns(v: unknown, p: string): string {
  const value = str(v, p);
  if (!/^(0|[1-9][0-9]{0,18})$/.test(value) || BigInt(value) > 9223372036854775807n) fail(p, '비음수 i64 ns 원 문자열', v);
  return value;
}
const REASON_KEY = /(^|_)blank_reason$/;

/**
 * The served advice is the preserved original (`public_document`) with the surface's SB-52 blank
 * reasons beside its nulls (ec 20/n): every key of the original is there with the same value at
 * every depth, and the only keys the served object adds are reason keys the original does not have.
 * Anything else — a changed, missing or extra non-reason value — is not the original.
 */
function sameOriginal(original: unknown, served: unknown): boolean {
  if (Array.isArray(original)) {
    return Array.isArray(served) && served.length === original.length && original.every((v, i) => sameOriginal(v, served[i]));
  }
  if (original !== null && typeof original === 'object') {
    if (served === null || typeof served !== 'object' || Array.isArray(served)) return false;
    const o = original as Record<string, unknown>;
    const s = served as Record<string, unknown>;
    for (const key of Object.keys(o)) {
      if (!Object.hasOwn(s, key) || !sameOriginal(o[key], s[key])) return false;
    }
    return Object.keys(s).every((key) => Object.hasOwn(o, key) || REASON_KEY.test(key));
  }
  return Object.is(original, served);
}

function count(v: unknown, p: string): number {
  const value = num(v, p);
  if (!Number.isSafeInteger(value) || value < 0) fail(p, '비음수 안전 정수', v);
  return value;
}
function record(v: unknown, p: string): ResearchRecord {
  const o = obj(v, p);
  return { sha: hash(has(o, 'document_sha256', p), `${p}.document_sha256`),
    analysisId: str(has(o, 'source_analysis_id', p), `${p}.source_analysis_id`),
    revision: str(has(o, 'source_revision', p), `${p}.source_revision`),
    cutoff: time(has(o, 'source_pit_cutoff', p), `${p}.source_pit_cutoff`),
    captureMode: oneOf(has(o, 'capture_mode', p), `${p}.capture_mode`, ['GENERATED_BEFORE_PUBLICATION', 'LATEST_BEFORE_REPLACEMENT']),
    captureNs: ns(has(o, 'archived_at_ns', p), `${p}.archived_at_ns`) };
}

export function parseResearchHistory(raw: unknown): ResearchHistoryEnvelope {
  return parseEnvelope(raw, RESEARCH_HISTORY_SCHEMA, (value, path) => {
    const o = obj(value, path);
    oneOf(has(o, 'as_of_scope', path), `${path}.as_of_scope`, [CAPTURE_SCOPE]);
    oneOf(has(o, 'historical_coverage', path), `${path}.historical_coverage`, ['CAPTURED_RECORDS_ONLY_NOT_RECONSTRUCTED']);
    oneOf(has(o, 'publication_status', path), `${path}.publication_status`, ['NOT_ESTABLISHED_BY_ARCHIVE_CAPTURE']);
    oneOf(has(o, 'execution_authority', path), `${path}.execution_authority`, ['RESEARCH_ONLY']);
    const market = oneOf(has(o, 'market', path), `${path}.market`, ['KR', 'US']);
    const symbol = str(has(o, 'symbol', path), `${path}.symbol`);
    const total = count(has(o, 'total', path), `${path}.total`), shown = count(has(o, 'shown', path), `${path}.shown`);
    const offset = count(has(o, 'offset', path), `${path}.offset`), skipped = count(has(o, 'skipped', path), `${path}.skipped`);
    const remaining = count(has(o, 'remaining', path), `${path}.remaining`);
    const nextOffset = has(o, 'next_offset', path) === null ? null : count(o.next_offset, `${path}.next_offset`);
    const records = list(has(o, 'records', path), `${path}.records`, record);
    const requestedRevision = has(o, 'requested_revision', path) === null ? null : hash(o.requested_revision, `${path}.requested_revision`);
    const asOfNs = has(o, 'as_of_ns', path) === null ? null : ns(o.as_of_ns, `${path}.as_of_ns`);
    if (shown !== records.length || shown > 100 || skipped !== Math.min(total, offset) || total !== skipped + shown + remaining
        || nextOffset !== (remaining > 0 ? skipped + shown : null)
        || new Set(records.map((r) => r.sha)).size !== records.length) fail(path, '원 판본 분모·페이지·내용 주소 일치', value);
    const selectedRaw = has(o, 'selected', path);
    let selected: ResearchHistoryData['selected'] = null;
    if (selectedRaw !== null) {
      const p = `${path}.selected`, item = obj(selectedRaw, p), meta = record(has(item, 'record', p), `${p}.record`);
      oneOf(has(item, 'current_comparison_status', p), `${p}.current_comparison_status`, ['NOT_REQUESTED_FOR_HISTORY_VIEW']);
      oneOf(has(item, 'content_status', p), `${p}.content_status`, ['CAPTURED_ORIGINAL_NOT_REVALIDATED_WITH_CURRENT_INPUTS']);
      const advice = jsonObjectOrNull(has(item, 'advice', p), `${p}.advice`) ?? fail(`${p}.advice`, '보존된 원 설명', null);
      if (advice.schema_version !== 'company_research_advice.v1' || advice.market !== market || advice.symbol !== symbol
          || advice.source_analysis_id !== meta.analysisId || advice.source_analysis_revision !== meta.revision
          || advice.source_pit_cutoff !== meta.cutoff || advice.execution_authority !== 'RESEARCH_ONLY'
          || boolOrNull(has(advice, 'eligible_for_live', p), `${p}.advice.eligible_for_live`) !== false || advice.order_calls !== 0
          || ['fact_sheet', 'macro_review', 'macro_input_receipt', 'knowledge_input_receipt', 'source_fingerprint'].some((key) => key in advice)
          || meta.sha !== requestedRevision) fail(p, '지정 원문·출처·설명 권한·비공개 사실 제외', selectedRaw);
      const macro = parseCompanyMacroReview(has(item, 'macro_review', p), `${p}.macro_review`) ?? fail(p, '원 연구 macro 검증 상태', null);
      if (macro.matchesCurrent !== null || (macro.status === 'CAPTURED_RESEARCH_INPUT'
          && (macro.sourceAnalysisId !== meta.analysisId || macro.sourceRevision !== meta.revision || macro.cutoff !== meta.cutoff))) fail(p, '현재 입력 재조인 없는 동일 원 연구', selectedRaw);
      const publicDocument = str(has(item, 'public_document', p), `${p}.public_document`);
      let decoded: unknown;
      try { decoded = JSON.parse(publicDocument); } catch { fail(p, '원 설명 공개 필드 JSON', publicDocument); }
      if (!sameOriginal(decoded, advice)) fail(p, '공개 설명 객체와 전송 원 문자열 일치(원문 칸 그대로 + SB-52 빈 사유만 추가)', publicDocument);
      selected = { record: meta, advice, macro, publicDocument };
    }
    if ((requestedRevision === null) !== (selected === null)) fail(path, '요청 SHA와 선택 원문 일치', value);
    for (const row of [...records, ...(selected ? [selected.record] : [])]) {
      if (asOfNs !== null && BigInt(row.captureNs) > BigInt(asOfNs)) fail(path, '지정 캡처 clock 이전 원문', value);
    }
    return { market, symbol, records, total, shown, offset, skipped, remaining, nextOffset, requestedRevision, asOfNs, selected };
  });
}

/** Worker calls this for fresh responses; address caches retain this exact validated envelope. */
export function assertResearchHistoryRequest(env: ResearchHistoryEnvelope, req: { market: string; symbol: string; revision?: string; asOfNs?: string; offset?: number }): void {
  const d = env.data;
  if (d.market !== req.market || d.symbol !== req.symbol || d.requestedRevision !== (req.revision ?? null)
      || d.asOfNs !== (req.asOfNs ?? null) || d.offset !== (req.offset ?? 0)) fail('$.data', '요청 종목·판본·캡처 시각·페이지 일치', d);
}
