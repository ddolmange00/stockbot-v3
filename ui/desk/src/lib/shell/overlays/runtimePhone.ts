/**
 * 러너 서랍(P-02 후보 · P-03 포지션)의 폰 글(정민님 10-26 폰 문법 — 머리 = 이름 · 손익 크게 · 상태 한 줄, 그 밑은 이름–값 묶음).
 * 데스크의 112px 이름 칸 표(35칸)를 묶음별 FactList 로 옮긴다. 값 · 사유는 서버 그대로 — 고르고 글자로 옮길 뿐(새 판정 없음).
 * 시나리오 · 결정 · 의도 · 정책 판 id, 무효 조건 식(`close < 980`), 진입 기회 코드는 툴팁(hint)에만 — 화면 글자는 사전 말.
 */
import { headClause } from '../../blank';
import type { CandidateRow, PositionRow } from '../../data/runtime';
import { bpText, rText } from '../../data/valuation';
import { kstStamp } from '../../format';
import { say, term, type Domain } from '../../glossary';
import { managementLines } from '../../pages/analysis/management';
import { fact } from '../../pages/auto/phoneFact';
import { bandText, decimalDirection, decimalText, distanceCell, markCell, raiseCell, tpCell, untilText } from '../../pages/auto/view';
import type { Fact } from '../../widgets/FactList.svelte';

/** 묶음 하나(소제목 + 이름–값 줄). */
export interface FactGroup {
  title: string;
  facts: Fact[];
}

const stampOf = (iso: string | null, nowMinute: number) => (iso ? kstStamp(iso, nowMinute) : null);
const dec = (v: string | null | undefined) => (v === null || v === undefined ? null : decimalText(v));

/** 사유 문장의 괄호 속 파일 · 식별자(`linked_ideas.json`, `runtime.sqlite`, `snake_case`)를 뗀 화면 글 — 문장 전체는 툴팁에 남긴다. */
export function plainReason(text: string): string {
  const out = text
    .replace(/\s*\([^()]*(?:[A-Za-z0-9]+\.(?:json|jsonl|sqlite|parquet|toml|ya?ml|csv|py|rs)\b|[a-z0-9]+_[a-z0-9_]+)[^()]*\)/g, '')
    .trim();
  return out || text;
}

/** 서버 문장 속 snake_case 코드 중 사전에 있는 것만 사전 말로(`instrument_workspaces` → 종목 작업공간). 모르는 코드는 그대로 둔다. */
export function wordsInText(text: string, domain: Domain): string {
  return text.replace(/\b[a-z][a-z0-9]*(?:_[a-z0-9]+)+\b/g, (m) => {
    const t = term(domain, m);
    return t?.known ? t.text : m;
  });
}

/** 코드 여럿 → 사전 말(모르는 코드는 개수만 — 원문은 툴팁). */
export function codeWords(domain: Domain, codes: readonly string[]): { text: string | null; hint: string | null } {
  if (codes.length === 0) return { text: null, hint: null };
  const known: string[] = [];
  let unknown = 0;
  for (const c of codes) {
    const t = term(domain, c);
    if (t?.known) known.push(t.text);
    else unknown += 1;
  }
  const parts = [...known, ...(unknown ? [`설명이 아직 없는 값 ${unknown}`] : [])];
  return { text: parts.join(' · '), hint: codes.join(' · ') };
}

/** 포지션 머리 — 이름 · 코드, 손익(청산 수수료 뺀 평가 손익) 크게 + 원가 대비, 상태 한 줄(단계 · 슬리브 · 킬). */
export function positionHead(p: PositionRow): { title: string; aside: string | null; line: string; value: string; tone: 'up' | 'down' | null; note: string | null } {
  const v = p.valuation;
  const net = v?.unrealized_net ?? null;
  const d = decimalDirection(net);
  const bp = v && v.unrealized_net_bp_of_cost !== null ? bpText(v.unrealized_net_bp_of_cost) : null;
  return {
    title: p.name ?? p.symbol ?? p.instrument_id,
    aside: p.symbol,
    line: `${say('positionPhase', p.phase)} · ${say('sleeve', p.sleeve)} · 킬 ${say('killState', p.kill)}`,
    value: net !== null ? decimalText(net) : '—',
    tone: d === 'up' || d === 'down' ? d : null,
    note: net !== null ? `평가 손익${bp ? ` · ${bp}` : ''}` : (headClause(v?.blank_reason).head || '평가 손익 없음'),
  };
}

/** 포지션 묶음 — 보유 · 손절과 익절 · 관리 프로필 · 존 기계 · 러너 기록. 데스크 표의 칸은 하나도 빼지 않는다(id 는 툴팁으로). */
export function positionGroups(p: PositionRow, nowMs: number, nowMinute: number): FactGroup[] {
  const v = p.valuation;
  const cur = v ? markCell(v.mark, nowMs) : null;
  const raise = raiseCell(p);
  const tc = tpCell(p);
  const z = p.zone;
  const groups: FactGroup[] = [
    {
      title: '보유',
      facts: [
        fact('수량', `${decimalText(p.qty)}주`),
        fact('평단', decimalText(p.avg_price)),
        fact('원가', decimalText(p.cost_basis)),
        ...(v && cur
          ? [
              fact('현재가(러너)', `${cur.text}${cur.stale ? ' · 낡음' : ''}`, null, cur.tip),
              fact('평가액', dec(v.market_value), v.blank_reason),
              fact('평가 손익(원가 대비)', dec(v.unrealized_gross), v.blank_reason),
              fact('청산 수수료 뺀 손익', v.unrealized_net ? `${decimalText(v.unrealized_net)}${v.unrealized_net_bp_of_cost !== null ? ` (${bpText(v.unrealized_net_bp_of_cost)})` : ''}` : null, v.blank_reason),
              fact('R 배수', rText(v.r_multiple_bp), v.r_blank_reason),
            ]
          : []),
      ],
    },
    {
      title: '손절 · 익절',
      facts: [
        fact('관리 기준가', dec(p.mark), '관리 기준가 없음'),
        fact('손절 최초 → 현재', `${dec(p.initial_stop) ?? '—'} → ${dec(p.stop) ?? '—'}`),
        ...(raise ? [fact('최근 손절 상향', raise.text, null, raise.tip)] : []),
        tc ? fact('TP1 guard · TP 선', tc.text, null, tc.tip) : fact('TP1 guard · TP 선', null, p.tp_lines_blank_reason ?? p.tp1_guard_blank_reason ?? '기록 없음'),
        fact('주당 위험', dec(p.per_share_risk), '주당 위험 없음'),
        fact('1R', decimalText(p.initial_risk_1r)),
        fact('보호 기한', stampOf(p.protection_due_at, nowMinute), '보호 기한 없음'),
        fact('청산 주문', `${p.exit_orders}건`),
      ],
    },
  ];
  if (p.management) {
    groups.push({ title: '관리 프로필', facts: managementLines(p.management).map((l) => (l.blank ? fact(l.label, null, l.text, l.tip) : fact(l.label, l.text, null, l.tip))) });
  } else if (p.management_blank_reason) {
    groups.push({ title: '관리 프로필', facts: [fact('관리 프로필 · 저항대', null, p.management_blank_reason)] });
  }
  if (z) {
    groups.push({
      title: `존 기계 · 개정 ${z.rev}`,
      facts: [
        fact('무효선 X · 계획 H', `X ${dec(z.x) ?? '—'} · H ${dec(z.h) ?? '—'}`),
        fact('지지(마지막 돌파 띠)', z.support ? bandText(z.support) : null, z.support_blank_reason ?? '기록 없음', z.support?.id ? `띠 id ${z.support.id}` : null),
        fact('지켜보는 띠', z.watch ? `${bandText(z.watch)}${z.touched !== null ? (z.touched ? ' · 닿음 — 거부 판정 가능' : ' · 아직 안 닿음') : ''}` : null, z.watch_blank_reason ?? '기록 없음'),
        ...(z.pending_add ? [fact('요청한 불타기', say('zoneAdd', z.pending_add))] : []),
        fact('기록만 한 존 사건', z.noted ? say('zoneNoted', z.noted) : null, z.noted_blank_reason ?? '기록 없음'),
        fact('보유 중 개정', z.revision_link ? '개정 연결 있음' : null, z.revision_link_blank_reason ?? '진입 시나리오 그대로', z.revision_link ? `링크 ${z.revision_link}` : null),
      ],
    });
  } else if (p.zone_blank_reason) {
    groups.push({ title: '존 기계', facts: [fact('존 기계', null, p.zone_blank_reason)] });
  }
  const nowRev = p.scenario_revision_now;
  groups.push({
    title: '러너 기록',
    facts: [
      fact('관리 전략 · 패키지', `${say('strategy', p.strategy)} · 판 ${p.package_version}`, null, `${p.strategy}@${p.package_version}`),
      fact('셋업 개정', nowRev !== null && nowRev !== p.scenario_revision ? `개정 ${nowRev}(진입 ${p.scenario_revision})` : `개정 ${nowRev ?? p.scenario_revision}`, null, `시나리오 ${p.scenario_id}${p.scenario_revision_now_blank_reason ? ` · ${p.scenario_revision_now_blank_reason}` : ''}`),
      fact('진입 결정', '기록 있음', null, `결정 ${p.entry_decision_id}`),
      fact('러너 반영 순번 · 행 판', `${p.applied_cursor} · ${p.row_version}`),
      fact('갱신', stampOf(p.updated_at, nowMinute), '갱신 시각 없음'),
    ],
  });
  return groups;
}

/** 후보 셋업 묶음 — 데스크 셋업 표 그대로의 칸(E · X · H 사다리는 화면이 따로 그린다). 정책 판 · 무효 식 · 진입 기회 코드는 툴팁. */
export function scenarioFacts(c: CandidateRow, nowMs: number, nowMinute: number): Fact[] {
  const s = c.scenario;
  if (!s) return [];
  const cur = c.current ? markCell(c.current, nowMs) : null;
  const dist = (level: Parameters<typeof distanceCell>[0]) => (c.distance && level ? distanceCell(level, c.distance).text : null);
  const toEntry = c.distance ? dist(c.distance.entry) : null;
  const toTarget = c.distance?.target ? dist(c.distance.target) : null;
  const toStop = c.distance?.stop ? dist(c.distance.stop) : null;
  const opp = codeWords('setup', s.entry_opportunities);
  return [
    ...(cur ? [fact('현재가(러너)', `${cur.text}${cur.stale ? ' · 낡음' : ''}`, null, cur.tip)] : []),
    fact('진입(E)', `${decimalText(s.entry)}${toEntry ? ` · 까지 ${toEntry}` : ''}`),
    ...(toStop ? [fact('손절(H)까지', toStop)] : []),
    fact('목표', s.target ? `${decimalText(s.target)}${toTarget ? ` · 까지 ${toTarget}` : ''}` : null, '목표 없음'),
    fact('기다리는 것', s.wait_label || null, '기록 없음'),
    fact('만료', `${stampOf(s.expiry_at, nowMinute) ?? '—'} · ${untilText(s.expiry_at, nowMinute)}`),
    fact('시장 문장', s.market_sentence || null, '기록 없음'),
    fact('진입 기회', opp.text, '기록 없음', opp.hint),
    fact('무효 조건', s.invalidation.length ? s.invalidation.map((i) => say('invalidation', i.kind)).join(' · ') : null, '무효 조건 없음', s.invalidation.map((i) => `${i.kind} ${i.spec}`).join(' · ') || null),
    fact('관리 정책', s.policy_version ? '기록 있음' : null, '정책 판 없음', s.policy_version ? `정책 판 ${s.policy_version}` : null),
  ];
}

/** 후보 상태 기록 — 발견 · 관찰 · 셋업 준비 · 종결 · 마지막 결정 · 주문(의도 id 는 툴팁) · 마지막 미진입 · 가격 행동 유형. */
export function candidateStateFacts(c: CandidateRow, nowMinute: number): Fact[] {
  return [
    fact('발견', stampOf(c.created_at, nowMinute), '—'),
    fact('관찰 시작', stampOf(c.observing_at, nowMinute), '—'),
    fact('셋업 준비', stampOf(c.ready_at, nowMinute), '—'),
    fact('종결', stampOf(c.ended_at, nowMinute), '—'),
    fact('마지막 결정', c.decision ? `${stampOf(c.decision.at, nowMinute) ?? '—'} · ${c.decision.read}` : null, '—'),
    fact('주문', c.order ? (stampOf(c.order.at, nowMinute) ?? '시각 없음') : null, '—', c.order ? `의도 ${c.order.intent_id}` : null),
    fact('마지막 미진입', c.last_why_not ? say('noTrade', c.last_why_not) : null, '—'),
    fact('가격 행동 유형', c.family ? `${say('family', c.family.family)} · ${stampOf(c.family.at, nowMinute) ?? '—'}` : null, '—'),
  ];
}
