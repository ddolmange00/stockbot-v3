/**
 * 판단 경로(STR-32 WP9) — 러너 기록을 옮기기만 하는가: 플레이북은 후보 필드(없으면 공백), 지연은 결정 링크 numbers 의 각인
 * (`fact_at_ns`·`decided_at_ns`·`order_at_ns`)만 읽고 차만 잰다, 막는 사실은 서버가 내린 부정 판정만, 없는 값은 계약 공백.
 */
import { describe, expect, it } from 'vitest';
import { parseRuntimeCandidate, type RuntimeCandidateData, type TapeNumber } from '../../data/runtime';
import type { GateItem } from '../../data/runtimeGates';
import { fixtureRuntime } from '../../fixtures';
import runtimeCandidateKr from '../../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_candidate_kr.json';
import { say } from '../../glossary';
import { GAPS, decisionPath, diffMs, latencyOf, msText, recordedOf } from './decisionPath';

const golden = (): RuntimeCandidateData =>
  parseRuntimeCandidate(structuredClone(fixtureRuntime('a', { kind: 'candidate', id: runtimeCandidateKr.data.candidate.candidate_id }))).data;

const num = (label: string, value: string): TapeNumber =>
  ({ label, value, raw: value, scale: 0, state: null, subject: null, reason: null, category: null }) as TapeNumber;

/** CAPITAL_DECISION 링크(전달 4)와 ENTRY_PM_INTENT 링크(전달 6)에 지연 각인을 얹은 사본. */
function stamped(): RuntimeCandidateData {
  const d = golden();
  const links = d.decision_evidence.groups[0].links;
  const cap = links.find((l) => l.kind === 'CAPITAL_DECISION')!;
  cap.numbers = [...(cap.numbers ?? []), num('fact_at_ns', '1791800000000000000'), num('decided_at_ns', '1791800000750000000')];
  const entry = links.find((l) => l.kind === 'ENTRY_PM_INTENT')!;
  entry.numbers = [
    ...(entry.numbers ?? []),
    num('fact_at_ns', '1791800060000000000'),
    num('decided_at_ns', '1791800061200000000'),
    num('order_at_ns', '1791800061450000000'),
  ];
  return d;
}

const gate = (o: Partial<GateItem>): GateItem =>
  ({ candidate_id: 'x', account: null, instrument: null, symbol: null, name: null, at: null, verdict: 'PASS', codes: ['PASS'], gate: null, reason: null, quality: null, condition: null, sized: null, not_previewed: null, ...o }) as GateItem;

describe('지연 — 결정 링크 numbers 의 각인만', () => {
  it('각인이 없으면(오늘 러너) 값 없이 계약 공백', () => {
    const v = decisionPath(golden(), null);
    expect(v.latency).toEqual({ value: null, gap: GAPS.latency });
  });

  it('각인을 실은 마지막 링크(전달 순서)의 세 시각과 두 차 — 러너 각인끼리의 뺄셈만', () => {
    const v = decisionPath(stamped(), null);
    expect(v.latency.gap).toBeNull();
    expect(v.latency.value).toMatchObject({
      link_kind: 'ENTRY_PM_INTENT',
      fact_at_ns: '1791800060000000000',
      order_at_ns: '1791800061450000000',
      fact_to_decision_ms: 1200,
      decision_to_order_ms: 250,
    });
  });

  it('한쪽 각인만 있으면 그 차는 null(짐작하지 않음) · 표지(state)는 값이 아님', () => {
    const d = golden();
    const cap = d.decision_evidence.groups[0].links.find((l) => l.kind === 'CAPITAL_DECISION')!;
    cap.numbers = [num('decided_at_ns', '5'), { ...num('fact_at_ns', '1'), state: 'NOT_READY' } as TapeNumber];
    const l = latencyOf(d.decision_evidence.groups[0].links)!;
    expect(l).toMatchObject({ fact_at_ns: null, decided_at_ns: '5', fact_to_decision_ms: null, decision_to_order_ms: null });
  });

  it('ns 차는 BigInt 로 정확히, 글자는 ms·초·분', () => {
    expect(diffMs('1791800000000000000', '1791800000000000001')).toBe(0.000001);
    expect(diffMs('1.5', '2')).toBeNull();
    expect(msText(250)).toBe('250ms');
    expect(msText(1200)).toBe('1.2초');
    expect(msText(125_000)).toBe('2분 5초');
    expect(msText(-40)).toBe('−40ms');
    expect(msText(null)).toBe('—');
  });
});

describe('플레이북 · 무장 · 확인 조건', () => {
  it('플레이북은 후보 필드 그대로, 없으면 공백 — 패키지·셋업 범위는 원문', () => {
    const v = decisionPath(golden(), null);
    expect(v.playbook).toEqual({ code: null, package: 'W01@' + golden().candidate.strategy_version, scope: 'base-1', gap: GAPS.playbook });
    const d = golden();
    d.candidate.playbook = 'PB-PULL';
    expect(decisionPath(d, null).playbook).toMatchObject({ code: 'PB-PULL', gap: null });
  });

  it('무장 = 서버 상태 그대로 + HOT·무장 시각은 공백, 확인 = 최근 미진입 판정 + 확인 TF 공백', () => {
    const v = decisionPath(golden(), null);
    expect(v.armed).toEqual({ state: 'SCENARIO_READY', entry_state: 'WATCH', gap: GAPS.hot });
    // 점수카드(§15): 지금 서버의 골든은 카드 없는 자본 결정 — 카드 null + 서버 사유 그대로, 계약 공백 아님.
    expect(v.score).toEqual({
      card: null,
      why: '점수 카드를 실은 자본 결정 없음 — 아직 자본 결정 전이거나 플레이북 점수를 매기지 않는 결정',
      gap: null,
    });
    // 옛 서버(score_card 칸 자체가 없음) — 파서가 없는 칸을 null 로 읽으니(`opt`) 카드도 사유도 null:
    // 계약 공백, 사유를 지어내지 않는다.
    const old: RuntimeCandidateData = { ...golden(), score_card: null, score_card_blank_reason: null };
    expect(decisionPath(old, null).score).toEqual({ card: null, why: null, gap: GAPS.score });
    expect(v.confirm.last?.missing_condition).toBe('can_trigger');
    expect(v.confirm.gap).toBe(GAPS.confirm);
  });
});

describe('다음 판단을 막는 사실 — 서버가 내린 부정 판정만', () => {
  it('막는 것이 없으면 빈 목록 + 단일 필드 공백', () => {
    const d = golden();
    d.no_trades = [];
    const v = decisionPath(d, gate({ verdict: 'PASS' }));
    expect(v.blockers).toEqual({ lines: [], gap: GAPS.blocked });
  });

  it('게이트 거부 · 최근 미진입 사유 · why_not 표지(같은 코드는 한 번) · 낡은 기준가 · 데이터 품질 · 종결 — 글자는 짧은 말, 사유는 툴팁', () => {
    const d = golden();
    d.candidate.last_why_not = 'ENTRY_HELD';
    d.no_trades[0].data_quality = 'DEGRADED';
    const lines = decisionPath(d, gate({ verdict: 'REFUSED', codes: ['GATE_2', 'STOP_TOO_WIDE', 'STOP_TOO_WIDE'], gate: '2', reason: 'STOP_TOO_WIDE' })).blockers.lines;
    expect(lines[0].tip).toMatch(/^러너 게이트 미리보기/);
    const texts = lines.map((l) => l.text);
    // 미진입 사유는 판정 시각을 툴팁 머리로.
    for (const code of d.no_trades[0].reasons) expect(lines.find((l) => l.tip === `마지막 미진입 판정 · 원 코드 ${code}`)?.at).toBe(d.no_trades[0].decided_at);
    expect(texts).toContain('진입 신호가 나왔지만 진입 보류 조건(하락 압력)이 서서 대기');
    expect(texts).toContain('판정 데이터 저하');
    // 같은 코드가 미진입 사유와 why_not 표지에 다 있으면 한 줄.
    d.candidate.last_why_not = d.no_trades[0].reasons[0];
    const once = decisionPath(d, null).blockers.lines.filter((l) => l.text === say('noTrade', d.no_trades[0].reasons[0], d.no_trades[0].reasons[0]));
    expect(once).toHaveLength(1);
    const closed = golden();
    closed.candidate.state = 'CLOSED';
    const first = decisionPath(closed, null).blockers.lines[0];
    expect(first.text).toMatch(/^종결/);
    expect(first.tip).toMatch(/^더 판단하지 않음/);
    // 종결 후보는 미진입 사유를 막는 것으로 세지 않는다.
    expect(decisionPath(closed, null).blockers.lines.some((l) => l.tip?.startsWith('마지막 미진입 판정'))).toBe(false);
  });
});

describe('기록만 한 값 — CAPITAL_DECISION 각인 그대로(거르지 않음)', () => {
  it('자본 결정 링크가 있으면 그 기록만 한 label 만, 없으면 빈 목록 · 링크 자체가 없으면 null', () => {
    const d = golden();
    expect(decisionPath(d, null).recorded).toMatchObject({ items: [] });
    const cap = d.decision_evidence.groups[0].links.find((l) => l.kind === 'CAPITAL_DECISION')!;
    cap.numbers = [...(cap.numbers ?? []), num('spread_bp', '42'), num('rr_below_floor', '1'), { ...num('setup_cap_reached', '1'), state: 'NOT_READY' } as TapeNumber];
    expect(recordedOf(d.decision_evidence.groups[0].links)?.items).toEqual([
      { label: 'rr_below_floor', value: '1' },
      { label: 'spread_bp', value: '42' },
    ]);
    expect(recordedOf([])).toBeNull();
  });

  it('기록만 한 값은 막는 사실 목록에 들어가지 않는다(거절 사유처럼 보이지 않게)', () => {
    const d = golden();
    const cap = d.decision_evidence.groups[0].links.find((l) => l.kind === 'CAPITAL_DECISION')!;
    cap.numbers = [num('rr_below_floor', '1'), num('spread_above_cap', '1')];
    d.no_trades = [];
    expect(decisionPath(d, null).blockers.lines).toEqual([]);
  });
});
