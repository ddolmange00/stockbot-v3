/**
 * 서버 사유 문장의 개발 글자를 화면 말로(정민님 10-26 폰 점검 — "consensus provider not configured" · "analysis.stage1" ·
 * "accnutAdtorNmNdAdtOpinion=UNAVAILABLE" 같은 글이 종목분석에 그대로 보였다). 사유의 사람 말은 그대로 두고 코드 조각만 바꾸거나 뺀다 —
 * 원인을 새로 지어내지 않는다. 원문은 `raw` 로 돌려 툴팁에 둔다(바뀐 것이 없으면 null).
 * `on = false`(데스크 폭)면 문장을 그대로 돌려준다 — 이번 폰 작업은 데스크 화면을 바꾸지 않는다(데스크에도 켜려면 호출부의 인자만 뺀다).
 */

/** `<원천> provider not configured` 의 원천 이름 → 화면 말(사전에 없는 원천은 이름 없이). */
const PROVIDER: Readonly<Record<string, string>> = {
  consensus: '컨센서스',
  investor_flow: '투자자 수급',
  ownership: '지분',
  short_flow: '공매도 거래',
  short_interest: '공매도',
  credit_balance: '신용잔고',
  news: '뉴스',
  calendar: '일정',
  earnings: '실적',
};

/** 소문자 점 이름(`analysis.stage1` · `ui.screener.v1`) — 숫자 사이 점(0.85)은 아니다. */
const DOTTED = /\b[a-z][a-z0-9_]*(?:\.[a-z0-9_]+)+\b/;
/** 경로(`data/lake/analysis/analysis_universe` · `C:\stock\…`). */
const PATH = /(?:[A-Za-z]:\\|\b[a-z_]+\/)[\w./\\-]+/;
/** 키=코드(`accnutAdtorNmNdAdtOpinion=UNAVAILABLE`). */
const KEY_CODE = /\b[A-Za-z][A-Za-z0-9_]*=[A-Z][A-Z0-9_]*\b/g;
/** 지문(16자 이상 16진). */
const HASH = /\b[0-9a-f]{16,}\b/g;

function provider(_: string, name: string): string {
  return PROVIDER[name] ? `${PROVIDER[name]} 원천이 아직 연결되지 않음` : '원천이 아직 연결되지 않음';
}

/** 개발 글자를 뺀 문장과 원문(바뀌었을 때만). 빈 입력은 그대로. */
export function plainWords(text: string | null | undefined, on = true): { text: string; raw: string | null } {
  if (!text || !on) return { text: text ?? '', raw: null };
  let s = text.replace(/\b([a-z_]+) provider not configured\b/g, provider);
  // 괄호 안이 코드 · 경로뿐이면(`(1단이 없는 까닭은 analysis.stage1)` · `(data/lake/…)`) 괄호째 뺀다.
  s = s.replace(/\s*\(([^()]*)\)/g, (whole, inner: string) => (DOTTED.test(inner) || PATH.test(inner) ? '' : whole));
  s = s.replace(KEY_CODE, '').replace(HASH, '');
  s = s
    .replace(new RegExp(PATH.source, 'g'), '')
    .replace(new RegExp(DOTTED.source, 'g'), '')
    .replace(/\s*[:·,]\s*(?=$|[)\]])/g, '')
    .replace(/\(\s*\)/g, '')
    .replace(/\s{2,}/g, ' ')
    .replace(/\s+([,.)])/g, '$1')
    .trim()
    .replace(/[:·,—-]\s*$/, '')
    .trim();
  if (s === text) return { text, raw: null };
  return { text: s || '서버 사유가 개발 기록뿐 — 원문은 툴팁', raw: text };
}
