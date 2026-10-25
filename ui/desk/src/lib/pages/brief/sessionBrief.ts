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
  type SessionBrief,
  type SessionBriefs,
} from '../../data/sessionBriefs';

export function marketCode(market: BriefMarket): BriefMarketCode {
  return market;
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
  /** 화면 글자 — 단계 이름(그 단계가 이미 지났으면 "· 지난 단계"). */
  metaText: string;
  /** 툴팁 — 세션일(거래소·시간대) · 입력 기준 시각 · 이전·없는 원천 수 · 해설 상태 · 지연. */
  metaTip: string;
}

/** 시간대 이름 → 짧은 표기(표현 전용). 모르는 이름은 원문. */
const ZONE_SHORT: Readonly<Record<string, string>> = { 'Asia/Seoul': 'KST', 'America/New_York': 'ET' };

/**
 * `stamp` = RFC3339 → 화면 시각(호출 쪽 형식 — 컴포넌트는 kstStamp). 제목 옆 한 줄(`metaText`) = 단계 이름만(2026-10-26 정민님 —
 * 세션일 · 거래소 · 입력 기준 시각 · 이전/없는 원천 수는 화면 글자가 아니라 툴팁 `metaTip`). 수는 서버가 센 값 그대로.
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
    metaText: brief?.stale ? `${say('briefPhase', phase, '단계 없음')} · 지난 단계` : say('briefPhase', phase, '단계 없음'),
    metaTip: parts.join(' · '),
  };
}

/**
 * 화면에 올릴 세션 요약 — 지금 세션(백엔드 세션 `ui.market_session.v1` 의 그 시장 `session_date`)의 해설만(2026-10-26 정민님:
 * LLM 작업이 10-05 부터 꺼져 09-28 요약이 오늘 것처럼 서 있던 것). 세션이 다르거나 · 지금 세션을 모르거나 · 해설 문단이 없으면
 * null — 구획째 그리지 않는다(왜 없는지 문장으로 칸을 채우지 않는다). 날짜는 서버 값끼리 같은지만 본다(시계로 추정하지 않음).
 */
export function currentBrief(view: SummaryView, sessionDate: string | null): SessionBrief | null {
  const brief = view.entry?.brief ?? null;
  if (!brief || brief.status !== 'PRODUCED' || !brief.headline || sessionDate === null) return null;
  const day = brief.session_date ?? view.block.session_date;
  return day === sessionDate ? brief : null;
}

/** 유의점이 빠진 입력을 되읊는 문장이면(“… 항목에 대한 정보가 없습니다”) 그리지 않는다 — 해석이 아니라 공백 안내다. */
export function caveatShown(text: string | null): string | null {
  if (!text) return null;
  return /(정보|자료|데이터|입력)(가|이)?\s*(없|부족|확인되지 않)/.test(text) ? null : text;
}

/**
 * 해설 글 속 소수 셋째 자리 이상 숫자("0.5435%" · "50.9273점")를 둘째 자리로 — 데스크 다른 칸과 같은 자릿수(표시만, 반올림).
 * 정수 · 소수 둘째 자리까지인 수 · 날짜("2026.09.28") · 판본 꼴("1.2.3")은 그대로.
 */
export function proseNumbers(text: string): string {
  return text.replace(/(?<![\d.,])(\d{1,3}(?:,\d{3})+|\d+)\.(\d{3,})(?![\d.])/g, (_m, i: string, f: string) => {
    const v = Number(`${i.replace(/,/g, '')}.${f}`);
    return i.includes(',') ? v.toLocaleString('ko-KR', { minimumFractionDigits: 2, maximumFractionDigits: 2 }) : v.toFixed(2);
  });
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
  // 숫자 = 데스크 자릿수(정수는 그대로, 소수는 둘째 자리 — "0.5435 %" 를 "0.54%" 로). 단위는 서버 값, % · %p 는 붙여 쓴다.
  if (typeof v === 'number' && Number.isFinite(v) && !Number.isInteger(v)) {
    const body = v.toLocaleString('ko-KR', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
    return fact.unit ? (fact.unit.startsWith('%') ? `${body}${fact.unit}` : `${body} ${fact.unit}`) : body;
  }
  return factText(fact);
}

/** 인용 사실 한 줄 — "이름 값 단위 (기준 · 시각)". 시각·날짜는 서버 값 그대로 넘기고 형식은 호출 쪽이 정한다. 이름이 없으면 사실 id 대신 빈 이름. */
export function citation(fact: BriefFact): { label: string; value: string; basis: string | null } {
  return {
    label: fact.label ?? '',
    value: factLine(fact),
    basis: fact.basis ? say('factBasis', fact.basis) : null,
  };
}
