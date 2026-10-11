/**
 * 관측 태그(계약 c, 2026-10-07) — 종합 탭 `body.observed_tags` 가드. 서버가 러너의 판독기(LakeInputs)와 태그 함수로 지금 이
 * 종목에 붙을 lake 태그(재무·수급·공매도 검색 태그 · 검색식 셋업 · 선정 품질)를 읽고, 태그마다 저장된 tag edge 행을 그대로
 * 붙인 것이다. 측정 상태·적중률·q·유의 여부는 전부 서버 값이고 화면은 다시 계산하지 않는다. 가중 0 관측.
 */
import { has, list, num, numOrNull, obj, oneOf, opt, str, strOrNull } from './guard';

export const EDGE_STATUSES = ['SIGNIFICANT', 'NOT_SIGNIFICANT', 'NO_SAMPLE', 'NOT_READY', 'NOT_MEASURED'] as const;
export type EdgeStatus = (typeof EDGE_STATUSES)[number];

export interface TagEdge {
  status: EdgeStatus;
  reason: string | null;
  /** FDR 을 함께 거는 묶음(base · scan_setup · select_quality) — 측정 대상이 아니면 null. */
  fdrFamily: string | null;
  treatN: number | null;
  treatHits: number | null;
  controlN: number | null;
  /** 이 태그가 붙은 후보의 적중률(층화 합동). */
  treatRate: number | null;
  /** 안 붙은 후보의 적중률. */
  controlRate: number | null;
  /** 위험차(MH). */
  edge: number | null;
  pValue: number | null;
  qValue: number | null;
  nInformative: number | null;
}

export interface ObservedTag {
  code: string;
  family: string;
  source: string;
  edge: TagEdge;
}

export interface TagSource {
  id: string;
  status: 'READ' | 'UNKNOWN';
  reason: string | null;
  present: number;
  undecided: { code: string; reason: string | null }[];
}

export interface TagEdgeHead {
  status: 'READY' | 'NOT_READY';
  reason: string | null;
  rule: string | null;
  asOfDate: string | null;
  hitThresholdPct: number | null;
  fdrLevel: number | null;
}

export type ObservedTags =
  | { kind: 'blank'; blankReason: string }
  | {
      kind: 'facts';
      /** 판단 권한 — 계약상 늘 `OBSERVATION_WEIGHT_0`(검증된 값). 화면의 관측 표지가 읽는다. */
      authority: 'OBSERVATION_WEIGHT_0';
      asOfSession: string;
      admissionDelayMinutes: number;
      weightNote: string;
      items: ObservedTag[];
      sources: TagSource[];
      tagEdge: TagEdgeHead;
      refreshProblem: string | null;
    };

function parseEdge(value: unknown, path: string): TagEdge {
  const e = obj(value, path);
  const n = (k: string) => numOrNull(opt(e, k), `${path}.${k}`);
  return {
    status: oneOf(has(e, 'status', path), `${path}.status`, EDGE_STATUSES),
    reason: strOrNull(has(e, 'reason', path), `${path}.reason`),
    fdrFamily: strOrNull(opt(e, 'fdr_family'), `${path}.fdr_family`),
    treatN: n('treat_n'),
    treatHits: n('treat_hits'),
    controlN: n('control_n'),
    treatRate: n('treat_rate'),
    controlRate: n('control_rate'),
    edge: n('edge'),
    pValue: n('p_value'),
    qValue: n('q_value'),
    nInformative: n('n_informative'),
  };
}

/** 없거나 null = 이 서버 판본이 블록을 내지 않음(null). */
export function parseObservedTags(value: unknown, path: string): ObservedTags | null {
  if (value === undefined || value === null) return null;
  const o = obj(value, path);
  const blankReason = strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`);
  if (blankReason !== null) return { kind: 'blank', blankReason };
  const authority = oneOf(has(o, 'authority', path), `${path}.authority`, ['OBSERVATION_WEIGHT_0'] as const);
  const h = obj(has(o, 'tag_edge', path), `${path}.tag_edge`);
  const hp = `${path}.tag_edge`;
  return {
    kind: 'facts',
    authority,
    asOfSession: str(has(o, 'as_of_session', path), `${path}.as_of_session`),
    admissionDelayMinutes: num(has(o, 'admission_delay_minutes', path), `${path}.admission_delay_minutes`),
    weightNote: str(has(o, 'weight_note', path), `${path}.weight_note`),
    items: list(has(o, 'items', path), `${path}.items`, (v, ip) => {
      const i = obj(v, ip);
      return {
        code: str(has(i, 'code', ip), `${ip}.code`),
        family: str(has(i, 'family', ip), `${ip}.family`),
        source: str(has(i, 'source', ip), `${ip}.source`),
        edge: parseEdge(has(i, 'edge', ip), `${ip}.edge`),
      };
    }),
    sources: list(has(o, 'sources', path), `${path}.sources`, (v, sp) => {
      const s = obj(v, sp);
      return {
        id: str(has(s, 'id', sp), `${sp}.id`),
        status: oneOf(has(s, 'status', sp), `${sp}.status`, ['READ', 'UNKNOWN'] as const),
        reason: strOrNull(has(s, 'reason', sp), `${sp}.reason`),
        present: num(has(s, 'present', sp), `${sp}.present`),
        undecided: list(has(s, 'undecided', sp), `${sp}.undecided`, (u, up) => {
          const x = obj(u, up);
          return { code: str(has(x, 'code', up), `${up}.code`), reason: strOrNull(has(x, 'reason', up), `${up}.reason`) };
        }),
      };
    }),
    tagEdge: {
      status: oneOf(has(h, 'status', hp), `${hp}.status`, ['READY', 'NOT_READY'] as const),
      reason: strOrNull(opt(h, 'reason'), `${hp}.reason`),
      rule: strOrNull(opt(h, 'rule'), `${hp}.rule`),
      asOfDate: strOrNull(opt(h, 'as_of_date'), `${hp}.as_of_date`),
      hitThresholdPct: numOrNull(opt(h, 'hit_threshold_pct'), `${hp}.hit_threshold_pct`),
      fdrLevel: numOrNull(opt(h, 'fdr_level'), `${hp}.fdr_level`),
    },
    refreshProblem: strOrNull(opt(o, 'refresh_problem'), `${path}.refresh_problem`),
  };
}
