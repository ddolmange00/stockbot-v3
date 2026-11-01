/**
 * 값이 없을 때 원인별 문장(정민님 2026-10-13 04:1x — "모름·알 수 없음 이따구로 해두면 뭔 의미냐, 오류면 오류로 정확하게").
 * 백엔드가 이미 내는 이유(상태 코드 · data_quality · blank_reason · 시각 · 진행도)를 사람이 읽는 문장으로 옮긴다 — 화면이 원인을
 * 지어내지 않는다. 서버가 값도 사유도 주지 않은 칸은 `NO_REASON` 으로 그렇다고 말한다(그 자리는 백엔드 보강 목록에 오른다).
 */
import { ago, kstStamp } from './format';

/** 서버가 값도 사유도 보내지 않음 — '모름' 대신(원인 = 사유 코드 없음). */
export const NO_REASON = '서버가 값도 사유도 보내지 않음';

/** 데이터 품질 코드 → 원인 문장. */
const QUALITY: Record<string, string> = {
  HEALTHY: '정상',
  DEGRADED: '품질 저하 — 입력 일부가 결손',
  STALE: '지연 — 마지막 값이 허용 시간보다 오래됨',
  MISSING: '입력 없음 — 원천이 이 값을 내지 않음',
  UNSUPPORTED: '이 원천이 지원하지 않는 값',
  CONFLICTED: '원천끼리 값이 다름',
  NOT_READY: '준비 중 — 원천이 첫 값을 아직 내지 않음',
  UNREADABLE: '읽기 오류 — 원천 파일·DB를 읽지 못함',
  ERROR: '오류',
};

export function qualityText(code: string | null | undefined): string {
  if (!code) return NO_REASON;
  return QUALITY[code] ?? '원천 상태 — 설명이 아직 없는 값';
}

/** 사유 머리의 코드(`CODE: 설명` · `CODE — 설명`) · 문장 전체가 코드인 사유. */
const CODE_HEAD = /^[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+(?::|\s+—)\s*/;
const WHOLE_CODE = /^[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)*$/;

/**
 * 서버 사유 문장에서 코드 글자를 뺀다(FIX-1025 E13 — 사용자 화면에 코드를 보이지 않는다): 머리 코드는 떼고 설명만, 문장 전체가
 * 코드면 아는 상태 말 또는 "사유 설명이 아직 없음". 사람 말은 그대로.
 */
export function plainReason(text: string): string {
  const head = CODE_HEAD.exec(text);
  if (head && head[0].length < text.length) return text.slice(head[0].length);
  if (WHOLE_CODE.test(text)) return QUALITY[text] ?? '사유 설명이 아직 없음';
  return text;
}

/** 서버 사유 문장이 있으면 그것(코드 글자는 뺌), 없으면 상태 코드의 원인 문장, 둘 다 없으면 NO_REASON. */
export function reasonText(blank: string | null | undefined, status?: string | null): string {
  if (blank) return plainReason(blank);
  if (status) return qualityText(status);
  return NO_REASON;
}

/** 지연 — 마지막 값의 시각과 경과. */
export function staleText(asOf: string | null, nowMs: number): string {
  return asOf ? `지연 — 마지막 값 ${kstStamp(asOf, nowMs)} (${ago(asOf, nowMs)})` : `지연 — ${NO_REASON}`;
}

/** 준비 중 — 진행도(가진 것 / 필요한 것). */
export function readyText(have: number | null, need: number | null, unit = ''): string {
  return have !== null && need !== null ? `준비 중 — ${have}/${need}${unit}` : `준비 중 — 진행도 ${NO_REASON}`;
}

/**
 * 긴 서버 · 사전 문장(`머리 — 설명`)을 화면 한 칸에 — 머리말만 글자로, 문장 전체는 툴팁(정민님 10-20 "글만 덕지덕지"). 자르지 않고
 * 구조(첫 ' — ')로 나눈다: 나눌 곳이 없으면 문장 그대로 · 툴팁 없음. 사실은 툴팁에 그대로 남는다.
 */
export function headClause(text: string | null | undefined): { head: string; tip: string | null } {
  if (!text) return { head: '', tip: null };
  const at = text.indexOf(' — ');
  return at > 0 ? { head: text.slice(0, at), tip: text } : { head: text, tip: null };
}

/** 서버 사유에 개발 말(원장 이름 snake_case · lake · job)이 섞였는지 — 섞였으면 화면 글자는 쉬운 말, 원문은 툴팁. */
export const DEV_WORDS = /[a-z0-9]_[a-z0-9]|\blake\b|\bjob\b/i;

/** 오류 — 원천 · 코드 · 메시지(서버 문장). */
export function errorText(source: string | null, message: string | null): string {
  return `오류${source ? ` — ${source}` : ''}${message ? ` · ${message}` : ''}`;
}
