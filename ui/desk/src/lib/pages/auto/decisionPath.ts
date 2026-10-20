/**
 * 판단 경로(STR-32 WP9 — 후보 하나를 러너가 지금 어떻게 다루는가): 플레이북 · 무장 · 확인 조건 · 지연(사실 → 결정 → 주문) ·
 * 다음 판단을 막는 사실. 순수 함수 — 러너 기록(`ui.runtime_candidate.v1`)과 게이트 미리보기(`ui.runtime_gates.v1`)를 옮길 뿐,
 * 화면이 판정하지 않는다. 러너가 아직 내지 않는 값은 계약 공백(`gap`)으로 남기고 짐작해 채우지 않는다.
 * - 지연: STR-32 §5 — 러너가 결정 링크 numbers 에 `fact_at_ns`·`decided_at_ns`·`order_at_ns` 를 각인한다(WP2). 화면은 그 각인을
 *   그대로 읽고, 둘 사이의 차만 잰다(러너가 잰 시각끼리의 뺄셈 — 새 판정 아님).
 * - 플레이북: 후보의 `playbook`(STR-32 §2 PB-*) — 없으면 공백. 셋업 → 플레이북 대응표를 화면이 다시 적용하지 않는다.
 */
import type { CandidateRow, EvidenceLink, NoTradeRow, RuntimeCandidateData, TapeNumber } from '../../data/runtime';
import type { GateItem } from '../../data/runtimeGates';
import { say } from '../../glossary';
import { gateShort } from './gates';
import type { ScoreCard } from './scoreCard';

/** 계약 공백 한 칸 — 필드 이름과 그 값을 낼 작업(STR-32). */
export interface PathGap {
  field: string;
  reason: string;
}

/** 지연 각인 이름(STR-32 §5 — 결정 링크 numbers 의 label). */
export const LATENCY_LABELS = ['fact_at_ns', 'decided_at_ns', 'order_at_ns'] as const;
type LatencyLabel = (typeof LATENCY_LABELS)[number];

export interface Latency {
  /** 각인이 실린 링크(가장 늦게 전달된 것). */
  link_kind: string;
  link_id: string;
  /** 각 시각(ns 10진 문자열 그대로) — 링크가 그 각인을 싣지 않았으면 null. */
  fact_at_ns: string | null;
  decided_at_ns: string | null;
  order_at_ns: string | null;
  /** 사실 → 결정 · 결정 → 주문(ms, 러너 각인끼리의 차) — 한쪽이라도 없으면 null. */
  fact_to_decision_ms: number | null;
  decision_to_order_ms: number | null;
}

export interface DecisionPathView {
  playbook: { code: string | null; package: string; scope: string; gap: PathGap | null };
  /** 플레이북 점수카드(STR-32 §0-2) — 결정 행에 싣는 자리가 정해지기 전에는 null + 공백. */
  /** card = 서버 카드, why = 카드가 없는 서버 사유, gap = 칸 자체가 없는 옛 서버. */
  score: { card: ScoreCard | null; why: string | null; gap: PathGap | null };
  armed: { state: string; entry_state: string | null; gap: PathGap };
  confirm: {
    /** 가장 최근 미진입 판정(서버 순서가 아닌 결정 시각 기준 최신 — 시각이 없으면 목록 첫째). */
    last: NoTradeRow | null;
    last_why_not: string | null;
    gap: PathGap;
  };
  latency: { value: Latency | null; gap: PathGap | null };
  /** 마지막 자본 결정(CAPITAL_DECISION)에 러너가 기록만 한 값 — 거르지 않은 관측이지 거절 사유가 아니다. 링크가 없으면 null. */
  recorded: { link_id: string; items: { label: string; value: string }[] } | null;
  blockers: { lines: Blocker[]; gap: PathGap };
}

/**
 * 막는 사실 한 줄 — `text` = 짧은 상태 말(사전), `tip` = 서버 문장 · 원 코드 전체, `at` = 그 판정 시각(있으면 툴팁 머리에 — 화면이
 * 분 단위로 적는다). 정민님 10-20 "글만 덕지덕지": 한 줄 = 짧은 말 하나, 긴 사유는 툴팁.
 */
export interface Blocker {
  text: string;
  tip: string | null;
  at: string | null;
}

/** CAPITAL_DECISION numbers 중 기록만 하는 label(c2 2026-10-13) — 게이트가 아니라 측정용 각인. */
export const RECORD_ONLY_LABELS = ['size_mult_recorded_only', 'rr_below_floor', 'spread_above_cap', 'spread_bp', 'setup_cap_reached'] as const;

/** 가장 늦게 전달된 CAPITAL_DECISION 링크의 기록만 한 값(서버 값 그대로) — 링크가 없으면 null, 링크는 있는데 각인이 없으면 빈 목록. */
export function recordedOf(links: readonly EvidenceLink[]): DecisionPathView['recorded'] {
  let best: EvidenceLink | null = null;
  for (const link of links) {
    if (link.kind !== 'CAPITAL_DECISION') continue;
    if (best === null || link.engine_delivery_seq > best.engine_delivery_seq) best = link;
  }
  if (best === null) return null;
  const items = RECORD_ONLY_LABELS.flatMap((label) => {
    const n = best.numbers?.find((x) => x.label === label && x.state === null);
    return n ? [{ label, value: n.value }] : [];
  });
  return { link_id: best.link_id, items };
}

export const GAPS = {
  score: { field: '점수·등급', reason: '옛 서버 — 점수카드 칸 없음(§15 insert_score_card 전)' },
  playbook: { field: '플레이북', reason: '러너 후보에 playbook 이 아직 없음 — STR-32 §2 PB-* (WP2·WP3 패키지 새 버전)' },
  hot: { field: 'HOT(M1 수신)·무장 시각', reason: '러너가 HOT 소속과 ARMED 전환 시각을 후보 행에 내지 않음 — STR-32 §1 L3 (WP1·WP2)' },
  confirm: { field: '확인 조건(M5) 상태', reason: '확인 TF(M5 되찾기·저점 높임 …)의 지금 상태를 러너가 내지 않음 — STR-32 §2 확인 칸 (WP2 confirm_tf · WP3 확인 커널)' },
  latency: { field: '판단 지연', reason: '결정 링크에 fact_at_ns·decided_at_ns·order_at_ns 각인이 아직 없음 — STR-32 §5 (WP2)' },
  blocked: { field: '다음 판단을 못 받는 이유(단일 필드)', reason: '러너가 "다음 판단 불가 사유"를 한 필드로 내지 않음 — 아래는 서버 기록 중 막는 사실을 나열한 것' },
} as const satisfies Record<string, PathGap>;

const valueOf = (numbers: TapeNumber[] | null, label: LatencyLabel): string | null =>
  numbers?.find((n) => n.label === label && n.state === null)?.value ?? null;

/** 두 ns 각인의 차(ms) — 정수 각인끼리만(BigInt 로 정확히), 아니면 null. */
export function diffMs(from: string | null, to: string | null): number | null {
  if (from === null || to === null || !/^-?\d+$/.test(from) || !/^-?\d+$/.test(to)) return null;
  return Number(BigInt(to) - BigInt(from)) / 1e6;
}

/** 결정 근거 링크 중 지연 각인을 실은 마지막 링크(전달 순서 기준). 없으면 null. */
export function latencyOf(links: readonly EvidenceLink[]): Latency | null {
  let best: EvidenceLink | null = null;
  for (const link of links) {
    if (!LATENCY_LABELS.some((l) => valueOf(link.numbers, l) !== null)) continue;
    if (best === null || link.engine_delivery_seq > best.engine_delivery_seq) best = link;
  }
  if (best === null) return null;
  const [fact, decided, order] = LATENCY_LABELS.map((l) => valueOf(best.numbers, l));
  return {
    link_kind: best.kind,
    link_id: best.link_id,
    fact_at_ns: fact,
    decided_at_ns: decided,
    order_at_ns: order,
    fact_to_decision_ms: diffMs(fact, decided),
    decision_to_order_ms: diffMs(decided, order),
  };
}

/** 지연 ms 를 사람 말로 — 1초 미만 ms, 1분 미만 초(소수 하나), 그 위 분·초. 음수는 그대로(각인 순서가 뒤집힌 사실을 숨기지 않음). */
export function msText(ms: number | null): string {
  if (ms === null) return '—';
  const sign = ms < 0 ? '−' : '';
  const a = Math.abs(ms);
  if (a < 1000) return `${sign}${Math.round(a)}ms`;
  if (a < 60_000) return `${sign}${(a / 1000).toFixed(1)}초`;
  const m = Math.floor(a / 60_000);
  const s = Math.round((a % 60_000) / 1000);
  return `${sign}${m}분 ${s}초`;
}

function latestNoTrade(rows: readonly NoTradeRow[]): NoTradeRow | null {
  let best: NoTradeRow | null = null;
  for (const r of rows) {
    if (best === null) best = r;
    else if (r.decided_at !== null && (best.decided_at === null || r.decided_at > best.decided_at)) best = r;
  }
  return best;
}

/**
 * 다음 판단을 막는 사실 — 서버가 스스로 내린 부정 판정만 옮긴다: 종결, 게이트 미리보기 거부·미리보기 안 됨, 최근 미진입 판정의 사유와
 * 러너의 마지막 why_not 표지(같은 코드는 한 번), 러너 기준가 낡음(서버 status), 최근 미진입 판정의 데이터 품질(정상 아님).
 * 보유(ACTIVE) · 종결 후보는 미진입 사유를 막는 것으로 세지 않는다(이미 들어갔거나 끝남).
 */
function blockersOf(c: CandidateRow, last: NoTradeRow | null, gate: GateItem | null): Blocker[] {
  const out: Blocker[] = [];
  if (c.state === 'CLOSED') {
    out.push({ text: c.terminal_reason ? `종결 · ${say('terminal', c.terminal_reason, c.terminal_reason)}` : '종결', tip: `더 판단하지 않음${c.terminal_reason ? ` · 원 코드 ${c.terminal_reason}` : ''}`, at: c.ended_at });
  }
  if (gate && (gate.verdict === 'REFUSED' || gate.verdict === 'NOT_PREVIEWED')) out.push({ text: gateShort(gate), tip: `러너 게이트 미리보기(지금) — ${gate.codes.join(' · ')}`, at: gate.at });
  const waiting = c.entry_state !== 'ACTIVE' && c.state !== 'CLOSED';
  const codes = waiting && last ? [...last.reasons] : [];
  for (const code of codes) out.push({ text: say('noTrade', code, code), tip: `마지막 미진입 판정 · 원 코드 ${code}`, at: last?.decided_at ?? null });
  if (waiting && c.last_why_not && !codes.includes(c.last_why_not)) {
    out.push({ text: say('noTrade', c.last_why_not, c.last_why_not), tip: `러너 마지막 미진입 표지 · 원 코드 ${c.last_why_not}`, at: null });
  }
  if (c.current?.status === 'STALE') out.push({ text: '현재가 낡음', tip: `러너 현재가 낡음${c.current.blank_reason ? ` — ${c.current.blank_reason}` : ''}`, at: null });
  if (last && last.data_quality !== 'HEALTHY') {
    out.push({ text: `판정 데이터 ${say('dataQuality', last.data_quality, last.data_quality)}`, tip: `최근 미진입 판정의 데이터 품질 · 원 코드 ${last.data_quality}`, at: last.decided_at });
  }
  return out;
}

/** `score` — 점수카드(서버 `score_card`, 없으면 서버 사유를 공백 칸으로; 옛 서버는 계약 공백). */
export function decisionPath(d: RuntimeCandidateData, gate: GateItem | null, score: ScoreCard | null = d.score_card ?? null): DecisionPathView {
  const c = d.candidate;
  const last = latestNoTrade(d.no_trades);
  const links = d.decision_evidence.groups.flatMap((g) => g.links);
  const latency = latencyOf(links);
  return {
    playbook: {
      code: c.playbook,
      package: `${c.strategy_id}@${c.strategy_version}`,
      scope: c.structural_scope,
      gap: c.playbook ? null : GAPS.playbook,
    },
    score: { card: score, why: score ? null : (d.score_card_blank_reason ?? null), gap: score || d.score_card_blank_reason ? null : GAPS.score },
    armed: { state: c.state, entry_state: c.entry_state, gap: GAPS.hot },
    confirm: { last, last_why_not: c.last_why_not, gap: GAPS.confirm },
    latency: { value: latency, gap: latency ? null : GAPS.latency },
    recorded: recordedOf(links),
    blockers: { lines: blockersOf(c, last, gate), gap: GAPS.blocked },
  };
}

