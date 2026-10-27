/**
 * 시스템 · 로그 폰 줄(10-27 폰 문법, 정민님 "저런느낌좋아" — 디스코드 표면 꼬리 118줄의 JSON 원문이 폰에서 44,000px 로 펼쳐지던 것):
 * 로그 한 줄을 시각 · 오류/경고 · 내용으로 읽어 한 행에 두고, 원문 전체는 누르면 시트에. 서버가 준 줄 글자에서 읽기만 한다 —
 * 오류 · 경고는 데스크 화면과 같은 글자 모양 검사(`ERRORISH` · `WARNISH`, 판정 아님), 시각은 줄이 적은 값(시간대가 적힌 것만 KST 로 옮김).
 * 모양 셋: JSON 줄(`{"ts", "level", "logger", "msg"}` — 디스코드 표면), `2026-10-27T00:20:06Z [ingest_daily] …`(일봉 적재),
 * 시간대 없는 `2026-09-25 14:00:00 INFO …`(그대로 둔다). 그 밖은 원문이 곧 내용.
 * 내용 속 긴 괄호 묶음은 개수로 접는다(10-28 — 미장 일봉 적재 `done market=US exit=0 results=[{…} 41개]` 가 폰 두 줄을 JSON 원문으로 채우던 것):
 * 40자 넘는 `[…]` · `{…}`(따옴표 안 괄호는 셈에서 뺌)가 JSON 이면 배열 `[41건]` · 객체 `{키 N개}`, 짝은 맞는데 JSON 이 아니면(파이썬 repr 등)
 * `[…]` · `{…}`. 세기만 하고 해석하지 않는다. 짧은 묶음 · 짝이 안 맞는 괄호는 그대로, 원문(`text` — 시트 · 데스크 줄)도 그대로.
 */

/** 오류·경고로 보이는 줄(글자 모양만 — 판정 아님). 데스크 줄 강조 · 요약 수와 같은 검사. */
export const ERRORISH = /\b(ERROR|CRITICAL|FATAL|Traceback|panicked|exit=[1-9])/;
export const WARNISH = /\b(WARN|WARNING)\b/;

export interface LogLine {
  /** 꼬리 안 줄 번호(1부터 — 데스크 줄 번호와 같음). */
  no: number;
  /** 원문 그대로. */
  text: string;
  err: boolean;
  warn: boolean;
  /** 시간대가 적힌 시각(ISO) — 없으면 null. */
  at: string | null;
  /** 시간대 없이 적힌 시각 글자('2026-09-25 14:00:00') — 옮기지 않고 그대로. */
  wall: string | null;
  /** 보일 내용 — JSON 이면 msg, `[꼬리표]` 줄이면 꼬리표 뒤, 시간대 없는 시각 줄이면 시각 · 등급 뒤, 아니면 원문. 긴 괄호 묶음은 개수로 접음(`foldPayloads`). */
  msg: string;
}

/** 이보다 긴 괄호 묶음만 접는다 — `{"exit": 0}` 같은 짧은 것은 읽히는 그대로. */
const FOLD_OVER = 40;

/** `start` 의 `[` · `{` 와 짝인 닫는 괄호 위치(따옴표 `"` · `'` 안은 셈에서 뺌, `\` 다음 글자는 건너뜀) — 짝이 없거나 어긋나면 -1. */
function closingOf(s: string, start: number): number {
  const want: string[] = [];
  let quote: string | null = null;
  for (let i = start; i < s.length; i++) {
    const c = s[i];
    if (quote !== null) {
      if (c === '\\') i++;
      else if (c === quote) quote = null;
      continue;
    }
    if (c === '"' || c === "'") quote = c;
    else if (c === '[') want.push(']');
    else if (c === '{') want.push('}');
    else if (c === ']' || c === '}') {
      if (want.pop() !== c) return -1;
      if (want.length === 0) return i;
    }
  }
  return -1;
}

/** 묶음 하나를 개수로 — JSON 배열 `[N건]` · 객체 `{키 N개}`, JSON 이 아니면 `[…]` · `{…}`. */
function foldSpan(span: string): string {
  try {
    const v: unknown = JSON.parse(span);
    if (Array.isArray(v)) return `[${v.length}건]`;
    if (v !== null && typeof v === 'object') return `{키 ${Object.keys(v).length}개}`;
  } catch {
    // 짝은 맞지만 JSON 이 아님(홑따옴표 repr 등) — 아래 말줄임.
  }
  return span.startsWith('[') ? '[…]' : '{…}';
}

/** 내용 속 바깥쪽 괄호 묶음 가운데 `FOLD_OVER` 자를 넘는 것을 개수로 접는다(머리말 참고). 짝이 안 맞는 괄호는 글자 그대로 두고 다음 글자부터 다시 찾는다. */
export function foldPayloads(msg: string): string {
  let out = '';
  let i = 0;
  while (i < msg.length) {
    const c = msg[i];
    const end = c === '[' || c === '{' ? closingOf(msg, i) : -1;
    if (end < 0) {
      out += c;
      i++;
      continue;
    }
    const span = msg.slice(i, end + 1);
    out += span.length > FOLD_OVER ? foldSpan(span) : span;
    i = end + 1;
  }
  return out;
}

/** 소수 초를 밀리초(셋째 자리)까지 — `2026-09-08T23:57:33.121072+00:00` 을 `Date.parse` 가 고르게 읽게. */
function isoOf(raw: string): string | null {
  const s = raw.trim().replace(' ', 'T').replace(/(\.\d{3})\d+/, '$1');
  if (!/(Z|[+-]\d{2}:?\d{2})$/.test(s)) return null;
  const ms = Date.parse(s);
  return Number.isNaN(ms) ? null : new Date(ms).toISOString();
}

const ISO_HEAD = /^(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:?\d{2}))\s+(?:\[[^\]]{1,64}\]\s+)?(.*)$/;
const WALL_HEAD = /^(\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}:\d{2})(?:[.,]\d+)?\s+(?:(?:DEBUG|INFO|WARNING|WARN|ERROR|CRITICAL)\s+)?(.*)$/;

export function parseLogLine(text: string, no: number): LogLine {
  const line = shapeOf(text, no);
  return { ...line, msg: foldPayloads(line.msg) };
}

/** 모양 셋(머리말)으로 읽은 줄 — 내용은 아직 접기 전. */
function shapeOf(text: string, no: number): LogLine {
  const base = { no, text, err: ERRORISH.test(text), warn: WARNISH.test(text) };
  const t = text.trim();
  if (t.startsWith('{')) {
    try {
      const o = JSON.parse(t) as Record<string, unknown>;
      if (o && typeof o === 'object') {
        const ts = typeof o.ts === 'string' ? o.ts : typeof o.time === 'string' ? o.time : null;
        const msg = typeof o.msg === 'string' ? o.msg : typeof o.message === 'string' ? o.message : null;
        if (msg !== null) return { ...base, at: ts ? isoOf(ts) : null, wall: null, msg };
      }
    } catch {
      // JSON 이 아니면 아래 글자 모양으로.
    }
  }
  const iso = ISO_HEAD.exec(t);
  if (iso) return { ...base, at: isoOf(iso[1]), wall: null, msg: iso[2] || t };
  const wall = WALL_HEAD.exec(t);
  if (wall) return { ...base, at: null, wall: wall[1].replace('T', ' '), msg: wall[2] || t };
  return { ...base, at: null, wall: null, msg: t };
}

/** 기본으로 볼 로그 — 읽은(OK) 것 가운데 마지막 수정이 가장 늦은 것, 없으면 첫 로그(41일 전 디스코드 표면을 먼저 열던 것). */
export function latestLog<T extends { status: string; modified_at: string | null }>(logs: readonly T[]): T | null {
  let best: T | null = null;
  for (const l of logs) {
    if (l.status !== 'OK') continue;
    if (!best || (l.modified_at ?? '') > (best.modified_at ?? '')) best = l;
  }
  return best ?? logs[0] ?? null;
}
