/**
 * 시스템 › 상태 'AI 선정 사용액' 한 줄(DESK-1101 §4-11 · §4-12, RUN P1-8 — 하루 국장+미장 $10 · 월 $200) 화면 말 — 순수 함수. 원천 =
 * `ui.ai_spend.v1`(서버 값 그대로): 사용액 · 한도 · 한도 상태 · 마지막 실행은 서버가 읽고 정했고, 여기서는 글자로 옮길 뿐이다.
 */
import type { AiSpendData, AiSpendMarket, AiSpendRun } from '../../data/aiGateOutcome';
import { kstHm } from '../../format';

export type SpendTone = 'ok' | 'warn' | 'crit';

/** 한 조각 — 글자 · 색 · 비어 있는 사유(툴팁). */
export interface SpendPart {
  key: string;
  text: string;
  tone: SpendTone;
  why: string | null;
}

/** `$4.12`. */
export function usd(v: number | null): string {
  return v === null ? '—' : `$${v.toFixed(2)}`;
}

/** 한도 — 소수 없는 값은 `$10`. */
function cap(v: number | null): string {
  return v === null ? '—' : Number.isInteger(v) ? `$${v}` : usd(v);
}

const RUN_WORD: Readonly<Record<AiSpendRun['status'], string>> = {
  RUNNING: '도는 중',
  COMPLETE: '완료',
  PARTIAL: '일부만',
  FAILED: '실패',
};

const MARKET_WORD = { KR: '국장', US: '미장' } as const;

function runText(m: AiSpendMarket, now: number): SpendPart {
  const name = MARKET_WORD[m.market];
  if (m.running) {
    const at = m.running.started_at ? `${kstHm(m.running.started_at, now)}부터` : '';
    if (m.running.stalled) {
      return { key: m.market, text: `${name} 선정 ${at} · 끝 기록 없이 3시간 넘음`, tone: 'warn', why: '시작 뒤 3시간이 지나도 실행 끝 기록이 없음' };
    }
    return { key: m.market, text: `${name} 선정 ${RUN_WORD.RUNNING} ${at}`.trimEnd(), tone: 'ok', why: null };
  }
  const r = m.last;
  if (!r) return { key: m.market, text: `${name} 선정 기록 없음`, tone: 'warn', why: m.last_blank_reason };
  const end = r.finished_at ? kstHm(r.finished_at, now) : null;
  const done = r.reviewed !== null && r.eligible !== null ? ` ${r.reviewed + (r.reused ?? 0)}/${r.eligible}` : '';
  const missing = r.missing ? ` · 못 함 ${r.missing}` : '';
  return {
    key: m.market,
    text: `${name} ${r.session.slice(5)} 세션 ${RUN_WORD[r.status]}${done}${missing}${end ? ` · ${end}` : ''}`,
    tone: r.status === 'COMPLETE' ? 'ok' : r.status === 'PARTIAL' ? 'warn' : 'crit',
    why: r.why.finished_at ?? null,
  };
}

/** 한 줄의 조각 — 오늘 선정 사용액 / 하루 한도 · 이번 달 사용액 / 월 한도 · 시장별 마지막 실행. */
export function spendParts(d: AiSpendData, now: number): SpendPart[] {
  const parts: SpendPart[] = [
    {
      key: 'day',
      text: `오늘 선정 ${usd(d.selection_today_usd)} / ${cap(d.daily_cap_usd)}${d.day_status === 'REACHED' ? ' 한도 닿음' : ''}`,
      tone: d.day_status === 'REACHED' ? 'crit' : d.selection_today_usd === null ? 'warn' : 'ok',
      why:
        d.day_status === 'REACHED'
          ? '하루 한도에 닿음 — 남은 후보는 AI 검수 없이 규칙대로'
          : (d.why.selection_today_usd ?? d.why.daily_cap_usd ?? null),
    },
    {
      key: 'month',
      text: `이번 달 ${usd(d.month_usd)} / ${cap(d.monthly_cap_usd)}${d.month_status === 'REACHED' ? ' 한도 닿음' : ''}`,
      tone: d.month_status === 'REACHED' ? 'crit' : d.month_usd === null ? 'warn' : 'ok',
      why:
        d.month_status === 'REACHED'
          ? '월 한도에 닿음 — 이번 달 남은 AI 호출 없음'
          : (d.why.month_usd ?? d.why.monthly_cap_usd ?? (d.month_scope === 'ALL_CALLS' ? '월 사용액 = AI 선정 · 리포트 · 진입 조언 호출 전부' : null)),
    },
  ];
  if (d.runs) parts.push(...d.runs.map((m) => runText(m, now)));
  else parts.push({ key: 'runs', text: 'AI 선정 실행 기록 없음', tone: 'warn', why: d.why.runs ?? null });
  return parts;
}
