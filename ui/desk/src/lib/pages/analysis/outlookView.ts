/**
 * 종목 종합 전망(§19.2) 한 줄 결론의 글자 — 서버 결론 코드(`conclusions`)를 사전(glossary)으로 옮겨 잇기만 한다. 판정하지 않는다:
 * 패턴·관점 비교·모아가기 자격은 서버 규칙표(`outlook.*.v1`)의 결과이고, 여기서는 순서와 구두점만 정한다.
 */
import type { OutlookData } from '../../data/outlook';
import { cellEntries, cellReason } from '../../data/reason';
import { say } from '../../glossary';

export interface OutlookLines {
  pattern: string;
  scenario: string;
  gem: string;
}

/** 세 결론 행(지평 비교는 판정하지 않는다 — 서버 `horizons.note`). */
export function outlookLines(d: OutlookData): OutlookLines {
  const c = d.conclusions;
  // 서버가 계산 전에 멈춘 응답(status_reason.code = PACKAGE_UNAVAILABLE·HISTORY_UNREADABLE)은 패턴 NOT_READY 의 뜻
  // ("완료 일봉이 모자람")과 다르다 — 그 사유를 그대로 옮긴다.
  const halted = d.status === 'NOT_READY' && d.status_reason?.code ? d.status_reason.code : null;
  const extra = c.pattern.tags.filter((t) => t !== c.pattern.code).map((t) => say('outlookPattern', t));
  const detector = c.pattern.code === 'BREAKOUT_LIVE' && c.pattern.detector ? ` — ${say('detector', c.pattern.detector)}` : '';
  const pattern = halted ? `차트 판정 보류 — ${say('scenarioVerdict', halted)}` : [say('outlookPattern', c.pattern.code) + detector, ...extra].join(' · ');

  const s04 = c.scenario.s04;
  const s04Text = s04.code ? `스윙 돌파(S04) ${say('scenarioVerdict', s04.code)}${s04.state ? ` · ${say('scenarioState', s04.state)}` : ''}` : '스윙 돌파(S04) 판정 없음';
  const scenario = halted ? '스윙 돌파(S04) 판정 보류' : `${s04Text} · ${say('outlookAcc', c.scenario.acc.code)}`;

  const g = c.hidden_gem;
  const gem = `${say('outlookGem', g.code)}${g.chart ? ` · 차트 조건 ${say('outlookVerdict', g.chart)}` : ''}`;
  return { pattern, scenario, gem };
}

/** 후보 카드·빠른 보기의 한 줄(세 결론을 잇는다). */
export function outlookOneLine(d: OutlookData): string {
  const l = outlookLines(d);
  return `${l.pattern} · ${l.scenario} · ${l.gem}`;
}

/** 세 지평 점수 한 줄("단타 — · 스윙 70.8 B · 중장기 66.7 B"). */
export function horizonScoresText(d: OutlookData): string {
  if (!d.horizons.scores.length) return '';
  return d.horizons.scores
    .map((s) => `${say('scoreHorizon', s.horizon)} ${s.score === null ? '—' : `${s.score.toFixed(1)}${s.grade ? ` ${s.grade}` : ''}`}`)
    .join(' · ');
}

const VALUE_LABEL: Readonly<Record<string, string>> = {
  sma50: '50일 평균',
  sma150: '150일 평균',
  sma200: '200일 평균',
  sma200_prev: '22거래일 전 200일 평균',
  close: '종가',
  high_52w: '52주 고가',
  from_high_pct: '고가 대비 하락(%)',
};

/** 추세 템플릿 항목의 측정값 한 줄("50일 평균 255,400 · …"). */
export function trendValuesText(values: Readonly<Record<string, string | number | null>>): string {
  return cellEntries(values)
    .map(([k, v]) => {
      const why = v === null ? cellReason(values, k) : null;
      return `${VALUE_LABEL[k] ?? k} ${v ?? '—'}${why === null ? '' : ` (${why})`}`;
    })
    .join(' · ');
}

const ACC_PART: Readonly<Record<string, string>> = {
  MARKET_GATE: '시장 방향 게이트',
  GRADE_A: '꿀종목 등급 A',
  THESIS_INTACT: '논지 유지',
};

/** 규칙표 이름(서버 판본 id 의 종류). */
export function ruleTitle(ruleId: string | undefined): string {
  if (ruleId?.includes('pattern')) return '패턴 결론 규칙';
  if (ruleId?.includes('acc')) return '모아가기 편입 자격 규칙';
  return '규칙';
}

/** 규칙표 한 행의 이름(서버 `rules.*.rows[].code|part`). */
export function ruleRowLabel(_ruleId: string | undefined, row: { code?: string; part?: string }): string {
  if (row.part) return ACC_PART[row.part] ?? row.part;
  const code = row.code ?? '';
  return say('outlookPattern', code, code);
}
