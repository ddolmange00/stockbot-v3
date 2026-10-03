/** Producer-owned SEC dimension facts and source evidence, with no exposure inference. */
import { date, fail, lenientList, list, looseId, num, obj, oneOf, str, strOrNull, time, type RowDefect } from './guard';

export interface XbrlDimensionRow {
  id: string; title: string; period: string; sourceUrl: string;
  proof: null | {
    status: 'OBSERVED' | 'NOT_READY'; reason: string | null;
    documentHash: string; acceptedAt: string; contextId: string; locator: string;
    periodStart: string | null; periodEnd: string; periodKind: 'DURATION' | 'INSTANT';
    concept: string; dimensions: { axis: string; member: string }[];
    rawText: string; unitRef: string | null; unitMeasures: string[];
    value: number | null; unit: string | null; scale: string; sign: string; format: string | null;
  };
}

export function parseXbrlDimensionRows(value: unknown, path = 'segment_facts.records'): XbrlDimensionRow[] {
  return list(value, path, (value, p) => {
    const row = obj(value, p);
    const sourceUrl = str(row.source_url, `${p}.source_url`);
    if (!sourceUrl.startsWith('https://')) fail(p, '원문 https 주소', sourceUrl);
    let proof: XbrlDimensionRow['proof'] = null;
    if (row.xbrl_evidence !== undefined && row.xbrl_evidence !== null) {
      const evidence = obj(row.xbrl_evidence, `${p}.xbrl_evidence`);
      if (evidence.schema !== 'xbrl_dimension_evidence.v1' || evidence.extractor_revision !== 'sec-dimension.v2.units_and_context' || evidence.publication_clock_basis !== 'SEC_ACCEPTANCE_METADATA_ONLY' || evidence.document_capture_status !== 'NOT_PROVIDED_BY_BYTES_LOADER') fail(p, '지원하는 원문 근거·시각 범위', evidence);
      const status = oneOf(evidence.value_status, `${p}.value_status`, ['OBSERVED', 'NOT_READY'] as const);
      const reason = strOrNull(evidence.exclusion_reason, `${p}.exclusion_reason`);
      if ((status === 'NOT_READY') !== Boolean(reason)) fail(p, '비교 부적격의 이유', evidence);
      const hash = str(evidence.document_sha256, `${p}.document_sha256`);
      if (!/^[a-f0-9]{64}$/.test(hash)) fail(p, '원문 SHA256', hash);
      const decoded = evidence.decoded_value === null ? null : num(evidence.decoded_value, `${p}.decoded_value`);
      const measures = list(evidence.unit_measures, `${p}.unit_measures`, str);
      if (status === 'OBSERVED' && (measures.length !== 1 || !/^\{http:\/\/www\.xbrl\.org\/2003\/(?:iso4217\}[A-Z]{3}|instance\}(?:shares|pure))$/.test(measures[0]) || !str(evidence.unit_ref, `${p}.unit_ref`) || !str(evidence.entity_identifier, `${p}.entity_identifier`) || evidence.entity_scheme !== 'http://www.sec.gov/CIK')) fail(p, '지원하는 단위 정의·SEC entity', evidence);
      const metrics = list(row.metrics, `${p}.metrics`, obj);
      const periodStart = evidence.period_start === null ? null : date(evidence.period_start, `${p}.period_start`);
      const periodEnd = date(evidence.period_end, `${p}.period_end`);
      const periodKind = oneOf(evidence.period_kind, `${p}.period_kind`, ['DURATION', 'INSTANT'] as const);
      const acceptedAt = time(evidence.accepted_at, `${p}.accepted_at`);
      const starts = metrics.filter((metric) => metric.key === 'period_start');
      if ((periodKind === 'DURATION') !== (periodStart !== null) || (periodStart !== null && periodStart > periodEnd) || periodEnd > acceptedAt.slice(0, 10) || row.period !== periodEnd || (periodStart !== null ? starts.length !== 1 || starts[0].value !== periodStart : starts.length !== 0)) fail(p, '같은 보고 기간·문맥', evidence);
      const values = metrics.filter((metric) => metric.key === 'value');
      if ('qname_resolution' in evidence) {
        const q = obj(evidence.qname_resolution, `${p}.qname_resolution`);
        if (Object.keys(q).length !== 5 || q.schema !== 'xbrl_source_qnames.v1' || q.basis !== 'ELEMENT_NAMESPACE_DECLARATIONS') fail(p, '원 QName 선언 해독 규칙', q);
        const bindings = obj(q.bindings, `${p}.bindings`);
        const expand = (value: unknown, path: string): string => {
          const name = str(value, path);
          if (!/^[A-Za-z_][\w.-]*:[A-Za-z_][\w.-]*$/.test(name)) fail(path, '접두어가 있는 원 QName', name);
          const [prefix, local] = name.split(':');
          const uri = str(bindings[prefix], `${path}.namespace`);
          if (/[{}\s]/.test(uri)) fail(path, '원 namespace URI', uri);
          return `{${uri}}${local}`;
        };
        if (q.concept !== expand(evidence.concept, `${p}.concept`)) fail(p, '계정 QName·원 선언 일치', q);
        const lexical = list(evidence.dimensions, `${p}.dimensions`, obj);
        const resolved = list(q.dimensions, `${p}.qname_dimensions`, obj);
        if (resolved.length !== lexical.length || resolved.some((row, i) => row.axis !== expand(lexical[i].axis, `${p}.axis`) || row.member !== expand(lexical[i].member, `${p}.member`))) fail(p, '차원 QName·원 선언 일치', q);
      }
      const unit = values.length === 1 ? str(values[0].unit, `${p}.value.unit`) : null;
      if (status === 'OBSERVED' && (decoded === null || values.length !== 1 || values[0].value !== decoded || measures.length !== 1 || measures[0].split('}').at(-1) !== unit)) fail(p, '단위 정의·해독한 값·표시 값 일치', evidence);
      if (status === 'NOT_READY' && values.length !== 0) fail(p, '비교 부적격 값 사용 금지', evidence);
      proof = {
        status, reason, documentHash: hash, acceptedAt, periodStart, periodEnd, periodKind,
        contextId: str(evidence.context_id, `${p}.context_id`), locator: str(evidence.locator, `${p}.locator`),
        concept: str(evidence.concept, `${p}.concept`),
        dimensions: list(evidence.dimensions, `${p}.dimensions`, (value, p) => {
          const pair = obj(value, p); return { axis: str(pair.axis, `${p}.axis`), member: str(pair.member, `${p}.member`) };
        }),
        rawText: str(evidence.raw_text, `${p}.raw_text`), unitRef: strOrNull(evidence.unit_ref, `${p}.unit_ref`), unitMeasures: measures,
        value: status === 'OBSERVED' ? decoded : null, unit, scale: str(evidence.scale, `${p}.scale`),
        sign: str(evidence.sign, `${p}.sign`), format: strOrNull(evidence.format, `${p}.format`),
      };
    }
    return { id: str(row.record_id, `${p}.record_id`), title: str(row.title, `${p}.title`), period: str(row.period, `${p}.period`), sourceUrl, proof };
  });
}

export function parseXbrlDimensionTable(value: unknown, path = 'segment_facts.records'): { rows: XbrlDimensionRow[]; defects: RowDefect[] } {
  const defects: RowDefect[] = [];
  const rows = lenientList(value, path, (value, p) => parseXbrlDimensionRows([value], p)[0], defects, looseId('record_id'));
  return { rows, defects };
}
