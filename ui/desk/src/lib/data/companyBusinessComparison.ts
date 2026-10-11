/** Backend-replayed retained business values. The desk never computes a return or eligibility. */
import { date, fail, has, list, num, numOrNull, obj, oneOf, str, strOrNull, time } from './guard';

export interface BusinessRecord {
  id: string; title: string; url: string; hash: string; documentHash: string;
  acceptedAt: string; acceptedRaw: string; context: string; locator: string;
}
export interface BusinessRow {
  id: string; concept: string; entity: string; dimensions: { axis: string; member: string }[];
  units: string[]; periodKind: string; currentInterval: (string | null)[]; priorInterval: (string | null)[];
  status: string; reason: string | null; current: number | null; prior: number | null;
  change: number | null; yoy: number | null; yoyReason: string | null;
  currentRecords: BusinessRecord[]; priorRecords: BusinessRecord[];
}
export interface CompanyBusinessComparison {
  sourceId: string; cutoff: string; sourceHash: string; status: string; reason: string | null;
  coverage: { source: number; excluded: number; domains: number; comparable: number; processing: number | null } | null;
  rows: BusinessRow[]; dispositions: { id: string; hash: string; status: string; reason: string | null }[]; limits: string[];
}
const sha = (v: unknown, p: string) => { const s = str(v, p); if (!/^[a-f0-9]{64}$/.test(s)) fail(p, 'SHA-256', v); return s; };
const count = (v: unknown, p: string) => { const n = num(v, p); if (!Number.isSafeInteger(n) || n < 0) fail(p, '음수 아닌 안전 정수', v); return n; };
const before = (a: string, b: string) => {
  // UTC clocks retain fractions beyond Date.parse's millisecond precision.
  if (a.slice(0, 19) !== b.slice(0, 19)) return a.slice(0, 19) < b.slice(0, 19);
  const fraction = (s: string) => /\.(\d+)/.exec(s)?.[1] ?? '';
  const l = fraction(a), r = fraction(b), width = Math.max(l.length, r.length);
  return l.padEnd(width, '0') <= r.padEnd(width, '0');
};

/** 생산자 계약의 판단 권한(검증 값 — 다르면 파싱 실패). 화면의 관측 표지가 읽는다. */
export const BUSINESS_COMPARISON_AUTHORITY = 'EXPLANATION_ONLY';

export function parseCompanyBusinessComparison(value: unknown, sourceId: string, cutoff: string, path = 'business_comparison'): CompanyBusinessComparison | null {
  if (value === undefined || value === null) return null;
  const o = obj(value, path);
  for (const [k, expected] of Object.entries({ schema: 'ui.company_business_comparison.v1', authority: BUSINESS_COMPARISON_AUTHORITY, trade_weight: 0,
    validation_scope: 'RETAINED_TYPED_SOURCE_QNAMES_AND_ARITHMETIC_NOT_UPSTREAM_OR_AVAILABILITY', source_analysis_id: sourceId, pit_cutoff: cutoff })) {
    if (o[k] !== expected) fail(`${path}.${k}`, String(expected), o[k]);
  }
  const dispositions = list(o.dispositions, `${path}.dispositions`, (v, p) => {
    const r = obj(v, p), status = oneOf(r.status, `${p}.status`, ['EXCLUDED', 'RETAINED_COMPARISON_DOMAIN'] as const);
    const reason = strOrNull(has(r, 'reason', p), `${p}.reason`);
    if ((status === 'EXCLUDED') !== (reason !== null && reason.length > 0)) fail(p, '제외 여부와 사유 일치', v);
    return { id: str(r.record_id, `${p}.record_id`), hash: sha(r.record_sha256, `${p}.record_sha256`), status, reason };
  });
  const indexed = new Map(dispositions.map(r => [r.id, r]));
  if (indexed.size !== dispositions.length) fail(path, '중복 없는 원 기록', value);
  const records = (v: unknown, p: string) => list(v, p, (v, p): BusinessRecord => {
    const r = obj(v, p), id = str(r.record_id, `${p}.record_id`), hash = sha(r.record_sha256, `${p}.record_sha256`);
    const acceptedAt = time(r.accepted_at_utc, `${p}.accepted_at_utc`);
    const acceptedRaw = str(r.accepted_at, `${p}.accepted_at`);
    if (!before(acceptedAt, cutoff) || Number.isNaN(Date.parse(acceptedRaw)) || Date.parse(acceptedRaw) !== Date.parse(acceptedAt)
        || indexed.get(id)?.status !== 'RETAINED_COMPARISON_DOMAIN' || indexed.get(id)?.hash !== hash
        || r.publication_clock_basis !== 'SEC_ACCEPTANCE_METADATA_ONLY' || r.document_capture_status !== 'NOT_PROVIDED_BY_BYTES_LOADER') fail(p, '당시 채택한 동일 원 기록·접수 시각', v);
    const url = str(r.source_url, `${p}.source_url`);
    if (!/^https:\/\/(?:www\.)?sec\.gov\/Archives\/edgar\/data\/[0-9]+\//i.test(url)) fail(p, 'SEC 공시 원문 주소', url);
    return { id, hash, acceptedAt, acceptedRaw, url, title: str(r.title, `${p}.title`), documentHash: sha(r.document_sha256, `${p}.document_sha256`),
      context: str(r.context_id, `${p}.context_id`), locator: str(r.locator, `${p}.locator`) };
  });
  const rows = list(o.rows, `${path}.rows`, (v, p): BusinessRow => {
    const r = obj(v, p), d = obj(r.domain, `${p}.domain`);
    const interval = (v: unknown, p: string) => {
      const a = list(v, p, (v, p) => v === null ? null : date(v, p));
      if (a.length !== 2 || a[1] === null || (d.period_kind === 'DURATION') !== (a[0] !== null) || (a[0] !== null && a[0] > a[1])) fail(p, '원 보고 기간', v);
      return a;
    };
    const currentRecords = records(r.current_records, `${p}.current_records`), priorRecords = records(r.prior_records, `${p}.prior_records`);
    for (const [key, recordList] of [['current_record_ids', currentRecords], ['prior_record_ids', priorRecords]] as const) {
      const ids = list(r[key], `${p}.${key}`, str);
      if (ids.length !== recordList.length || ids.some((id, i) => id !== recordList[i].id) || new Set(ids).size !== ids.length) fail(p, '원 기록 참조 일치', v);
    }
    if (!currentRecords.length || d.entity_scheme !== 'http://www.sec.gov/CIK'
        || r.selection !== 'LATEST_RETAINED_PERIOD_PER_EXACT_DOMAIN_NOT_COMPANY_LATEST' || r.comparison !== 'YOY_SAME_CALENDAR_BOUNDARIES_LEAP_DAY_CLAMP') fail(p, '보존된 동일 사업·기간 비교', v);
    const status = oneOf(r.status, `${p}.status`, ['NOT_READY', 'COMPARABLE_REPORTED_VALUES'] as const);
    const reason = strOrNull(has(r, 'reason', p), `${p}.reason`), current = numOrNull(has(r, 'current_value', p), `${p}.current_value`), prior = numOrNull(has(r, 'prior_value', p), `${p}.prior_value`);
    const change = numOrNull(has(r, 'change', p), `${p}.change`), yoy = numOrNull(has(r, 'yoy_pct', p), `${p}.yoy_pct`), yoyReason = strOrNull(has(r, 'yoy_blank_reason', p), `${p}.yoy_blank_reason`);
    if (status === 'COMPARABLE_REPORTED_VALUES' ? reason !== null || current === null || prior === null || change === null || !priorRecords.length || (yoy === null) !== (yoyReason !== null)
      : !reason || change !== null || yoy !== null) fail(p, '미확인 수량·계산 사유 구분', v);
    return { id: sha(r.id, `${p}.id`), concept: str(d.concept, `${p}.concept`), entity: str(d.entity_identifier, `${p}.entity`),
      dimensions: list(d.dimensions, `${p}.dimensions`, (v, p) => { const d = obj(v, p); return { axis: str(d.axis, `${p}.axis`), member: str(d.member, `${p}.member`) }; }),
      units: list(d.unit_measures, `${p}.units`, str), periodKind: oneOf(d.period_kind, `${p}.period_kind`, ['DURATION', 'INSTANT'] as const),
      currentInterval: interval(r.current_interval, `${p}.current_interval`), priorInterval: interval(r.prior_interval, `${p}.prior_interval`),
      status, reason, current, prior, change, yoy, yoyReason, currentRecords, priorRecords };
  });
  if (new Set(rows.map(r => r.id)).size !== rows.length) fail(path, '중복 없는 비교 도메인', value);
  const c = o.coverage === null ? null : obj(o.coverage, `${path}.coverage`);
  const coverage = c ? { source: count(c.source_records, `${path}.coverage.source`), excluded: count(c.excluded_records, `${path}.coverage.excluded`),
    domains: count(c.comparison_domains, `${path}.coverage.domains`), comparable: count(c.comparable_domains, `${path}.coverage.comparable`),
    processing: numOrNull(has(c, 'component_document_processing_coverage', path), `${path}.coverage.processing`) } : null;
  if (coverage && (coverage.source !== dispositions.length || coverage.excluded !== dispositions.filter(r => r.status === 'EXCLUDED').length
    || coverage.domains !== rows.length || coverage.comparable !== rows.filter(r => r.status === 'COMPARABLE_REPORTED_VALUES').length
    || coverage.processing !== null && (coverage.processing < 0 || coverage.processing > 1))) fail(path, '원 입력·제외·비교 분모 일치', value);
  const status = oneOf(o.status, `${path}.status`, ['NOT_READY', 'PARTIAL_REPORTED_COMPARISONS'] as const);
  const reason = strOrNull(has(o, 'reason', path), `${path}.reason`);
  if ((status === 'PARTIAL_REPORTED_COMPARISONS') !== rows.some(r => r.status === 'COMPARABLE_REPORTED_VALUES') || (status === 'NOT_READY' ? !reason : reason !== null)
      || !coverage && (rows.length !== 0 || dispositions.length !== 0 || reason !== 'BUSINESS_DIMENSION_SOURCE_MISSING')) fail(path, '자료 충족 상태와 근거 일치', value);
  return { sourceId, cutoff, sourceHash: sha(o.source_input_sha256, `${path}.source_input_sha256`), status, reason, coverage, rows, dispositions, limits: list(o.limits, `${path}.limits`, str) };
}
