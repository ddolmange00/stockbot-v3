/**
 * 사유 코드 사전 — 정본 `rust/stock-reasons/registry/*.toml`(84 레지스트리, STAGE-BOUNDARIES §5)에서 생성한
 * `generated/reasons.v1.json` 을 그대로 읽는다. 화면은 코드를 새로 해석하지 않는다: (소유, 코드) → 한국어 · 종류 · 심각도 ·
 * 툴팁 문장, `{인자}` 자리는 생산자가 보낸 인자로만 채운다. 사전에 없는 코드는 원문 그대로 `known: false`(숨기지 않는다).
 * 생성 파일은 Rust 시험 `desk_dictionary_equals_the_registry` 가 정본과 같게 지킨다(`STOCK_REASONS_UPDATE=1` 로 다시 씀).
 */
import doc from './generated/reasons.v1.json';
import { kstHm, tradeDay } from './format';

export type ReasonKind = 'decision' | 'wait' | 'refuse' | 'unjudged' | 'data_gap' | 'fault' | 'record';
export type ReasonSeverity = 'info' | 'notice' | 'warn' | 'critical';

export interface ReasonEntry {
  owner: string;
  code: string;
  ko: string;
  detail: string | null;
  kind: ReasonKind;
  severity: ReasonSeverity;
  family: string | null;
  input_state: string | null;
  input: string | null;
  measure: string[];
  evidence: string[];
  args: { name: string; type: string }[];
  aliases: string[];
  same_as: string | null;
  distinct: string | null;
  markets: string[];
  market_note: string | null;
  retired: { since: string; by: string | null; why: string } | null;
  legacy: boolean;
}

interface RegistryDoc {
  schema: string;
  owners: { id: string; ko: string }[];
  families: { id: string; ko: string; detail: string | null }[];
  inputs: { id: string; ko: string; source: string[] }[];
  reasons: ReasonEntry[];
}

const REGISTRY = doc as unknown as RegistryDoc;
if (REGISTRY.schema !== 'reasons.v1') throw new Error(`사유 사전 스키마 ${REGISTRY.schema} — reasons.v1 이 아님`);

const BY_KEY = new Map<string, ReasonEntry>();
const BY_CODE = new Map<string, ReasonEntry[]>();
for (const e of REGISTRY.reasons) {
  for (const spelling of [e.code, ...e.aliases]) {
    BY_KEY.set(`${e.owner}:${spelling}`, e);
    BY_CODE.set(spelling, [...(BY_CODE.get(spelling) ?? []), e]);
  }
}
const OWNERS = new Map(REGISTRY.owners.map((o) => [o.id, o.ko]));
const INPUTS = new Map(REGISTRY.inputs.map((i) => [i.id, i.ko]));
const FAMILIES = new Map(REGISTRY.families.map((f) => [f.id, f]));

/** (소유, 코드 또는 옛 철자)의 행 — 없으면 null. */
export function reasonEntry(owner: string, code: string): ReasonEntry | null {
  return BY_KEY.get(`${owner}:${code}`) ?? null;
}

/**
 * 소유를 모르는 자리(옛 문자열 칸)에서 코드 하나 — `owners` 순서대로 찾고, 주지 않으면 그 철자를 가진 소유가 하나일 때만 답한다
 * (여러 소유가 다른 뜻으로 쓰는 철자는 소유 없이 옮기지 않는다).
 */
export function reasonByCode(code: string, owners: readonly string[] = []): ReasonEntry | null {
  for (const o of owners) {
    const e = reasonEntry(o, code);
    if (e) return e;
  }
  if (owners.length > 0) return null;
  const all = BY_CODE.get(code) ?? [];
  return all.length === 1 ? all[0] : null;
}

/** 소유 · 입력 · 가족의 한국어 이름(없으면 null). */
export function ownerName(id: string): string | null {
  return OWNERS.get(id) ?? null;
}
export function inputName(id: string): string | null {
  return INPUTS.get(id) ?? null;
}
export function familyName(id: string): string | null {
  return FAMILIES.get(id)?.ko ?? null;
}

/** 사유 한 개 — 와이어 `{owner, code, args}`(판단 층 · 입력 상태 원인) 또는 소유 없는 옛 문자열. */
export interface ReasonRefLike {
  owner?: string | null;
  code: string;
  args?: Readonly<Record<string, unknown>> | null;
}

export interface ReasonTerm {
  /** 화면 글자 — 사전에 있으면 한국어(인자 채움), 없으면 원 코드. */
  text: string;
  /** 생산자 원 코드. */
  code: string;
  /** 사전에 있는 코드인가. */
  known: boolean;
  /** 인자를 모두 사람 말로 옮겼나(번역 못 한 인자는 원문 그대로 들어가고 false). */
  complete: boolean;
  /** 툴팁 문장(사전 설명 + 글자에 안 쓴 인자). */
  detail: string | null;
  entry: ReasonEntry | null;
}

function nsToIso(ns: number): string {
  return new Date(ns / 1e6).toISOString();
}

/** 인자 한 개를 타입대로 사람 말로 — [text, 번역했나]. 타입 단어는 레지스트리 어휘(u64 · ts · input · reason …, `[t]` 목록, 끝 `?`). */
function argText(type: string, value: unknown): [string, boolean] {
  const base = type.replace(/\?$/, '');
  if (base.startsWith('[') && base.endsWith(']')) {
    const items = Array.isArray(value) ? value : [value];
    const parts = items.map((v) => argText(base.slice(1, -1), v));
    return [parts.map((p) => p[0]).join(' · '), parts.every((p) => p[1])];
  }
  switch (base) {
    case 'u64':
    case 'i64':
      return typeof value === 'number' ? [value.toLocaleString('ko-KR'), true] : [String(value), typeof value === 'string'];
    case 'ts':
      if (typeof value === 'number') return [kstHm(nsToIso(value)), true];
      return typeof value === 'string' ? [kstHm(value), true] : [String(value), false];
    case 'date':
      return typeof value === 'string' && /^\d{4}-\d{2}-\d{2}$/.test(value) ? [tradeDay(value), true] : [String(value), false];
    case 'input': {
      const name = typeof value === 'string' ? inputName(value) : null;
      return name ? [name, true] : [String(value), false];
    }
    case 'reason': {
      if (typeof value === 'string') {
        const t = reasonTerm({ code: value });
        return [t.text, t.known && t.complete];
      }
      if (value !== null && typeof value === 'object' && typeof (value as ReasonRefLike).code === 'string') {
        const t = reasonTerm(value as ReasonRefLike);
        return [t.text, t.known && t.complete];
      }
      return [String(value), false];
    }
    case 'text':
    case 'dec':
      return [String(value), true];
    default:
      // atom · row — 술어 · 표 행 이름(한국어 이름은 특징 층 술어 표가 낼 때까지 원문).
      return [String(value), false];
  }
}

/** 툴팁에 붙는 인자의 이름표(레지스트리 인자 이름 → 화면 말). 이름표가 없는 인자는 값만 붙는다(원 이름을 보이지 않는다). */
const ARG_LABEL: Readonly<Record<string, string>> = {
  as_of: '기준',
  since: '부터',
  limit: '허용',
  producer: '생산자',
  error: '오류',
  why: '이유',
  detail: '세부',
  machine: '단계',
  causes: '원인',
  cause: '원인',
  sources: '원천',
  market: '시장',
  feature: '특징',
  have: '있음',
  need: '필요',
  want: '필요',
  table: '표',
  row: '행',
  atoms: '조건',
  name: '이름',
  number: '번호',
};

/**
 * 사유 한 개 → 화면 말. `{인자}` 는 같은 이름의 인자로 채운다(없는 인자는 그 자리를 비우지 않고 "인자 없음"으로 드러낸다).
 * 글자에 쓰지 않은 인자는 툴팁 문장 뒤에 `이름표 값` 으로 붙는다(`machine` 은 소유 이름으로).
 */
export function reasonTerm(ref: ReasonRefLike, owners: readonly string[] = []): ReasonTerm {
  const entry = ref.owner ? reasonEntry(ref.owner, ref.code) : reasonByCode(ref.code, owners);
  if (!entry) return { text: ref.code, code: ref.code, known: false, complete: false, detail: null, entry: null };
  const args = ref.args ?? {};
  const types = new Map(entry.args.map((a) => [a.name, a.type]));
  const used = new Set<string>();
  let complete = true;
  const text = entry.ko.replace(/\{([a-z][a-z0-9_]*)\}/g, (_, name: string) => {
    used.add(name);
    if (!Object.hasOwn(args, name) || args[name] === null || args[name] === undefined) {
      complete = false;
      return '(인자 없음)';
    }
    const [t, ok] = argText(types.get(name) ?? 'text', args[name]);
    if (!ok) complete = false;
    return t;
  });
  const rest = Object.entries(args)
    .filter(([name, v]) => !used.has(name) && v !== null && v !== undefined)
    .map(([name, v]) => {
      const value = name === 'machine' && typeof v === 'string' ? (ownerName(v) ?? v) : argText(types.get(name) ?? 'text', v)[0];
      return Object.hasOwn(ARG_LABEL, name) ? `${ARG_LABEL[name]} ${value}` : value;
    });
  const detail = [entry.detail, ...rest].filter((x): x is string => x !== null && x !== '').join(' · ') || null;
  return { text, code: ref.code, known: true, complete, detail, entry };
}

/** 등록된 사유 수(시스템 화면 · 시험). */
export const REASON_COUNT = REGISTRY.reasons.length;
