/**
 * 생산자 값(형식 미정 JSON)을 읽히게 보이는 구조 렌더러의 순수 부분 — 형태 분류 · 스칼라 서식 · 표 열(ValueView.svelte 가 그린다).
 * 값은 바꾸지 않는다. 서식은 보이는 글자만 바꾸고, 원값과 다르게 보이는 경우(반올림한 숫자 · null · 이름표를 붙인 키)는 원값을
 * 툴팁(키보드 포커스로도)에 둔다.
 *   객체 → 키/값 행 · 객체 배열 → 표(열 = 키 합집합, 식별 열 먼저) · 스칼라 배열 → " · " 로 잇기 · 그 밖의 배열 → 항목 목록.
 *   참/거짓은 예/아니오, 사전에 있는 코드는 화면 말(glossary codeText) — 원값은 툴팁.
 */

import { codeText } from '../../glossary';

export type ScalarValue = string | number | boolean | null;

export type Shape =
  | { kind: 'scalar'; value: ScalarValue }
  | { kind: 'object'; entries: [string, unknown][] }
  | { kind: 'table'; columns: string[]; rows: Readonly<Record<string, unknown>>[] }
  | { kind: 'list'; items: ScalarValue[] }
  | { kind: 'mixed'; items: unknown[] }
  | { kind: 'empty-array' }
  | { kind: 'empty-object' };

export function isScalar(value: unknown): value is ScalarValue {
  return value === null || typeof value === 'string' || typeof value === 'number' || typeof value === 'boolean';
}

export function isRecord(value: unknown): value is Readonly<Record<string, unknown>> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/** 표에서 앞에 세우는 식별 열(이 순서) — 생산자 키가 알파벳순이라 이름 열이 오른쪽 끝으로 밀리는 것을 막는다(표시 순서만). */
const LEAD_COLUMNS: readonly string[] = ['name', 'label', 'sector', 'symbol', 'board', 'code', 'title', 'at', 'effective_date', 'rank'];

/** 표 열 = 행들의 키 합집합 — 식별 열을 앞에, 나머지는 처음 나온 순서. */
export function tableColumns(rows: readonly Readonly<Record<string, unknown>>[]): string[] {
  const seen = new Set<string>();
  for (const row of rows) for (const key of Object.keys(row)) seen.add(key);
  const lead = LEAD_COLUMNS.filter((k) => seen.has(k));
  return [...lead, ...[...seen].filter((k) => !lead.includes(k))];
}

/** 값의 형태. JSON 밖의 값(undefined · 함수 등)은 없으므로 스칼라가 아니고 배열·객체도 아니면 문자열로 읽은 스칼라다. */
export function shapeOf(value: unknown): Shape {
  if (isScalar(value)) return { kind: 'scalar', value };
  if (Array.isArray(value)) {
    if (value.length === 0) return { kind: 'empty-array' };
    if (value.every(isRecord)) return { kind: 'table', columns: tableColumns(value), rows: value };
    if (value.every(isScalar)) return { kind: 'list', items: value };
    return { kind: 'mixed', items: value };
  }
  if (isRecord(value)) {
    const entries = Object.entries(value);
    return entries.length ? { kind: 'object', entries } : { kind: 'empty-object' };
  }
  return { kind: 'scalar', value: String(value) };
}

/** 펼침 단추 글자 — 객체 "{n개 키}", 배열 "[n개]". 스칼라면 null. */
export function containerLabel(value: unknown): string | null {
  if (Array.isArray(value)) return `[${value.length}개]`;
  if (isRecord(value)) return `{${Object.keys(value).length}개 키}`;
  return null;
}

/** 표 칸 안의 펼침 단추 — "[n]" · "{n}". */
export function cellLabel(value: unknown): string | null {
  if (Array.isArray(value)) return `[${value.length}]`;
  if (isRecord(value)) return `{${Object.keys(value).length}}`;
  return null;
}

export interface ScalarText {
  kind: 'number' | 'string' | 'null' | 'bool';
  /** 보이는 글자. */
  text: string;
  /** 원값(툴팁) — 보이는 글자가 원값과 달라 보일 때만(반올림한 숫자 · null · 빈 문자열). */
  exact: string | null;
  /** 긴 문장(표 칸에서 줄바꿈해 폭을 묶는다) — 공백 없는 식별자·경로는 끊지 않고 한 줄(표 틀이 가로로 민다). */
  long: boolean;
}

const numFmt = new Intl.NumberFormat('en-US', { maximumFractionDigits: 4 });
/** 표 칸에서 긴 문장으로 보는 길이(공백이 있는 문자열만). */
const LONG_TEXT = 32;

/**
 * 스칼라 서식 — 숫자 = 자릿수 구분 · 소수 최대 4자리(반올림했으면 원값 툴팁) · 음수는 − 기호, 문자열 = 원문 그대로(줄바꿈 허용),
 * null = "—"(원문 null 은 툴팁), bool = 예 / 아니오(원문 true·false 는 툴팁).
 */
export function formatScalar(value: ScalarValue): ScalarText {
  if (value === null) return { kind: 'null', text: '—', exact: 'null', long: false };
  if (typeof value === 'boolean') return { kind: 'bool', text: value ? '예' : '아니오', exact: String(value), long: false };
  if (typeof value === 'number') {
    const text = numFmt.format(value).replace(/^-/, '−');
    const rounded = Number(numFmt.format(value).replace(/,/g, '')) !== value;
    return { kind: 'number', text, exact: rounded ? String(value) : null, long: false };
  }
  if (value === '') return { kind: 'string', text: '""', exact: '빈 문자열', long: false };
  const said = codeText(value);
  if (said !== null) return { kind: 'string', text: said, exact: `원 코드 ${value}`, long: false };
  return { kind: 'string', text: value, exact: null, long: value.length > LONG_TEXT && /\s/.test(value) };
}
