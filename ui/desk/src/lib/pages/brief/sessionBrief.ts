/**
 * I 세션 요약 칸의 표현 모델 — `ui.briefing.v1` `session_briefs` 에서 지금 탭(통합·국장·미장)의 칸과 고른 단계(장전·장중·장마감)를
 * 고른다. 값·판정(기본 단계, 지연, 인용 사실)은 서버 것 그대로 — 여기서는 고르고 화면 말로 옮기기만 한다.
 */
import type { BriefMarket } from '../../router.svelte';
import { say, term, type Domain } from '../../glossary';
import {
  BRIEF_PHASES,
  factText,
  phaseOf,
  type BriefFact,
  type BriefMarketCode,
  type BriefPhase,
  type MarketBriefs,
  type PhaseEntry,
  type SessionBriefs,
} from '../../data/sessionBriefs';

export function marketCode(market: BriefMarket): BriefMarketCode {
  return market === 'all' ? 'ALL' : market;
}

export interface PhaseOption {
  id: BriefPhase;
  label: string;
}

export interface SummaryView {
  block: MarketBriefs;
  phase: BriefPhase | null;
  entry: PhaseEntry | null;
  /** 세그먼트 — 세 단계 모두(없는 단계도 골라서 "생산 전" 사유를 볼 수 있다). 이름 뒤 "·없음"은 서버 상태가 MISSING 일 때. */
  options: PhaseOption[];
  tone: 'ok' | 'warn' | 'muted';
  metaText: string;
}

/** 시간대 이름 → 짧은 표기(표현 전용). 모르는 이름은 원문. */
const ZONE_SHORT: Readonly<Record<string, string>> = { 'Asia/Seoul': 'KST', 'America/New_York': 'ET' };

/**
 * `stamp` = RFC3339 → 화면 시각(호출 쪽 형식 — 컴포넌트는 kstStamp). 제목 옆 한 줄: 단계 · 세션일(거래소·시간대) · 입력 기준 시각 ·
 * 이전 원천 n · 없는 원천 n · (해설 없음) · (지연). 수는 서버가 센 값 그대로.
 */
export function summaryView(
  briefs: SessionBriefs,
  market: BriefMarket,
  chosen: BriefPhase | null,
  stamp: (iso: string) => string = (iso) => iso,
): SummaryView {
  const block = briefs.markets[marketCode(market)];
  const { phase, entry } = phaseOf(block, chosen);
  const brief = entry?.brief ?? null;
  const tone = !brief ? 'muted' : brief.stale || brief.status !== 'PRODUCED' ? 'warn' : 'ok';
  const h = brief?.header ?? null;
  const clock = h
    ? [h.calendar ? say('exchange', h.calendar) : null, h.timezone ? (ZONE_SHORT[h.timezone] ?? h.timezone) : null].filter(Boolean).join(' · ')
    : '';
  const parts = [
    say('briefPhase', phase, '단계 없음'),
    block.session_date ? `세션 ${block.session_date}${clock ? `(${clock})` : ''}` : null,
    h?.inputs_as_of ? `입력 기준 ${stamp(h.inputs_as_of)}` : null,
    h && h.stale_input_count > 0 ? `이전 원천 ${h.stale_input_count}` : null,
    h && h.absent_input_count > 0 ? `없는 원천 ${h.absent_input_count}` : null,
    brief && brief.status !== 'PRODUCED' ? say('status', brief.status) : null,
    brief?.stale ? say('status', 'STALE') : null,
  ].filter((x): x is string => !!x);
  return {
    block,
    phase,
    entry,
    options: BRIEF_PHASES.map((id) => ({
      id,
      label: block.phases[id].status === 'MISSING' ? `${say('briefPhase', id)}·없음` : say('briefPhase', id),
    })),
    tone,
    metaText: parts.join(' · '),
  };
}

/** 단계·사유 코드를 열쇠로 쓰는 사실 값(옛 판 러너 사실 — 지금 생산자는 글로 보낸다)의 열쇠를 옮길 사전. */
const KEY_DOMAINS: readonly Domain[] = ['candidateState', 'terminal', 'positionPhase'];

function keyText(key: string): string {
  for (const d of KEY_DOMAINS) {
    const t = term(d, key);
    if (t?.known) return t.text;
  }
  return key;
}

/** 사실 값 한 줄 — 목록은 쉼표로, 코드 열쇠 객체는 "관찰 2건 · 시나리오 준비 90건"처럼(원문 JSON 을 그리지 않는다). */
export function factLine(fact: BriefFact): string {
  const v = fact.value;
  if (Array.isArray(v)) return v.map(String).join(', ');
  if (v !== null && typeof v === 'object') {
    const unit = fact.unit ?? '';
    return Object.entries(v as Record<string, unknown>)
      .map(([k, x]) => `${keyText(k)} ${Array.isArray(x) ? x.map(String).join(', ') : typeof x === 'number' ? `${x.toLocaleString('ko-KR')}${unit}` : String(x)}`)
      .join(' · ');
  }
  return factText(fact);
}

/** 인용 사실 한 줄 — "이름 값 단위 (기준 · 시각)". 시각·날짜는 서버 값 그대로 넘기고 형식은 호출 쪽이 정한다. */
export function citation(fact: BriefFact): { label: string; value: string; basis: string | null } {
  return {
    label: fact.label ?? fact.fact_id,
    value: factLine(fact),
    basis: fact.basis ? say('factBasis', fact.basis) : null,
  };
}
