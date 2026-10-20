/**
 * 사유 코드 사전 — 정본 `rust/stock-reasons/registry/*.toml`(84 레지스트리, STAGE-BOUNDARIES §5)에서 생성한
 * `generated/reasons.v1.json` 을 그대로 읽는다. 화면은 코드를 새로 해석하지 않는다: (소유, 코드) → 한국어 · 종류 · 심각도 ·
 * 툴팁 문장, `{인자}` 자리는 생산자가 보낸 인자로만 채운다. 사전에 없는 코드는 원문 그대로 `known: false`(숨기지 않는다).
 * 생성 파일은 Rust 시험 `desk_dictionary_equals_the_registry` 가 정본과 같게 지킨다(`STOCK_REASONS_UPDATE=1` 로 다시 씀).
 *
 * 사전(1,768행, gzip 약 65KB)은 JS 번들에 넣지 않는다 — §11 초기 JS 예산(250KB, 10-11 실측 229.5KB) 밖의 해시 이름 정적 자산으로
 * 부팅 때 한 번 받는다(`loadRegistry`, 서버가 /assets 를 압축·캐시). 받기 전·실패 때 조회는 null(화면은 원 코드 + 툴팁),
 * 받으면 상태가 바뀌어 그 값을 읽은 화면이 다시 그린다. 스플래시는 사전이 오거나 실패할 때까지 걷히지 않는다(App 준비 훅).
 * 시험은 `installRegistry` 로 JSON 을 바로 넣는다(vitest setup).
 */
import registryUrl from './generated/reasons.v1.json?url';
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
  sources: { id: string; ko: string }[];
  reasons: ReasonEntry[];
}

/** 받은 사전의 색인 — 바뀌면 통째로 갈아 끼운다(읽은 화면이 다시 그린다). */
interface Index {
  count: number;
  byKey: Map<string, ReasonEntry>;
  byCode: Map<string, ReasonEntry[]>;
  owners: Map<string, string>;
  inputs: Map<string, string>;
  sources: Map<string, string>;
  families: Map<string, { id: string; ko: string; detail: string | null }>;
}

let index = $state.raw<Index | null>(null);
let status = $state<'loading' | 'ready' | 'failed'>('loading');
let failure = $state<string | null>(null);

/** 사전 문서를 색인으로 — 스키마가 다르면 거부(화면이 짐작하지 않는다). */
export function installRegistry(doc: unknown): void {
  const registry = doc as RegistryDoc;
  if (registry === null || typeof registry !== 'object' || registry.schema !== 'reasons.v1' || !Array.isArray(registry.reasons)) {
    throw new Error(`사유 사전 스키마가 reasons.v1 이 아님(${String((registry as { schema?: unknown } | null)?.schema)})`);
  }
  const byKey = new Map<string, ReasonEntry>();
  const byCode = new Map<string, ReasonEntry[]>();
  for (const e of registry.reasons) {
    for (const spelling of [e.code, ...e.aliases]) {
      byKey.set(`${e.owner}:${spelling}`, e);
      const held = byCode.get(spelling);
      if (held) held.push(e);
      else byCode.set(spelling, [e]);
    }
  }
  index = {
    count: registry.reasons.length,
    byKey,
    byCode,
    owners: new Map(registry.owners.map((o) => [o.id, o.ko])),
    inputs: new Map(registry.inputs.map((i) => [i.id, i.ko])),
    sources: new Map(registry.sources.map((x) => [x.id, x.ko])),
    families: new Map(registry.families.map((f) => [f.id, f])),
  };
  status = 'ready';
  failure = null;
}

/** 부팅 때 한 번(main.ts) — 해시 이름 정적 자산을 받는다. 실패는 상태와 원인으로 남긴다(주의 목록 · 준비 훅). */
export async function loadRegistry(): Promise<void> {
  try {
    const response = await fetch(registryUrl, { cache: 'force-cache' });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    installRegistry(await response.json());
  } catch (error) {
    status = 'failed';
    failure = `사유 사전(${registryUrl})을 받지 못함 — ${error instanceof Error ? error.message : String(error)}`;
  }
}

/** 사전 상태 — loading(받는 중) · ready · failed. */
export function registryStatus(): 'loading' | 'ready' | 'failed' {
  return status;
}

/** 받지 못한 원인(받았거나 받는 중이면 null). */
export function registryFailure(): string | null {
  return failure;
}

/** 등록된 사유 수(받기 전 0). */
export function reasonCount(): number {
  return index?.count ?? 0;
}

/** (소유, 코드 또는 옛 철자)의 행 — 없으면(사전을 받기 전 포함) null. */
export function reasonEntry(owner: string, code: string): ReasonEntry | null {
  return index?.byKey.get(`${owner}:${code}`) ?? null;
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
  const all = index?.byCode.get(code) ?? [];
  return all.length === 1 ? all[0] : null;
}

/** 소유 · 입력 · 가족의 한국어 이름(없으면 null). */
export function ownerName(id: string): string | null {
  return index?.owners.get(id) ?? null;
}
export function inputName(id: string): string | null {
  return index?.inputs.get(id) ?? null;
}
/** 원천 id 의 화면 이름(백엔드 공백 G8 — 레지스트리 `_inputs.toml` [[source]]). */
export function sourceName(id: string): string | null {
  return index?.sources.get(id) ?? null;
}

/**
 * `a+b+c` 꼴 원천 칸 → 화면 글자(이름을 " · " 로). 사전에 없는 id 는 "이름 없는 원천 n" 으로 세고(원 id 는 호출자가 툴팁에),
 * 칸이 비면 "—".
 */
export function sourceText(raw: string | null): string {
  if (raw === null || raw === '') return '—';
  const names: string[] = [];
  let unnamed = 0;
  for (const id of raw.split('+').map((x) => x.trim()).filter(Boolean)) {
    const n = sourceName(id);
    if (n) names.push(n);
    else unnamed += 1;
  }
  if (!names.length && !unnamed) return '—';
  return [...names, ...(unnamed ? [`이름 없는 원천 ${unnamed}`] : [])].join(' · ');
}

export function familyName(id: string): string | null {
  return index?.families.get(id)?.ko ?? null;
}

/** 사유 한 개 — 와이어 `{owner, code, args}`(판단 층 · 입력 상태 원인) 또는 소유 없는 옛 문자열. */
export interface ReasonRefLike {
  owner?: string | null;
  code: string;
  args?: Readonly<Record<string, unknown>> | null;
}

/**
 * 레지스트리 글 형식 한 개(`CODE` · `CODE{name=value,…}` — Rust `ReasonRef::parse_text` 의 짝) → 사유 참조. 정수 값은 수로, 나머지는
 * 글자 그대로. 이 형식이 아니면(문장 · 중괄호가 어긋남 · 같은 이름 두 번) null — 호출자는 그 글을 사유 문장으로 쓴다.
 */
export function parseReasonText(text: string): ReasonRefLike | null {
  const m = /^([A-Z][A-Z0-9_]*)(?:\{([^{}]*)\})?$/.exec(text.trim());
  if (!m) return null;
  const args: Record<string, unknown> = {};
  for (const pair of (m[2] ?? '').split(',').filter((p) => p !== '')) {
    const at = pair.indexOf('=');
    const name = pair.slice(0, at);
    const value = pair.slice(at + 1);
    if (at <= 0 || value.includes('=') || Object.hasOwn(args, name)) return null;
    args[name] = /^-?\d+$/.test(value) ? Number(value) : value;
  }
  return { code: m[1], args };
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

/**
 * 인자 한 개를 타입대로 사람 말로 — [text, 번역했나]. 타입 단어는 레지스트리 어휘(u64 · ts · input · reason …, `[t]` 목록, 끝 `?`).
 * `siblings` = 같은 사유의 인자 — 코드만 온 `reason` 인자(텍스트 형식 `CODE{…,cause=INPUT_MISSING,input=bars_m1}`)는 그 원인의 자리를
 * 형제 인자로 채운다("1분봉 없음").
 */
function argText(type: string, value: unknown, siblings: Readonly<Record<string, unknown>> = {}): [string, boolean] {
  const base = type.replace(/\?$/, '');
  if (base.startsWith('[') && base.endsWith(']')) {
    const items = Array.isArray(value) ? value : [value];
    const parts = items.map((v) => argText(base.slice(1, -1), v, siblings));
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
        const t = reasonTerm({ code: value, args: siblings });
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
  // 계획기 5관문 — 섹터 보유 상한 SECTOR_HOLD_CAP{sector,held} · 자본 순위 GATE_RANK_RESERVED{rank,above,reserved}(정민님 2026-10-20 · 10-21).
  sector: '섹터',
  held: '보유 · 매수 중',
  rank: '순위',
  above: '위 후보',
  reserved: '떼어 둔 금액',
};

/**
 * 닫힌 낱말 인자의 값 → 화면 말(인자 이름별 — 레지스트리 인자 타입에는 값 사전이 없다). 원문 값은 사유의 원 코드와 함께 툴팁에 남는다.
 */
// 지금 값 사전이 있는 인자는 없다 — PLAN_GATE_PARITY{check=…}(관문 확인 칸)는 de B4(cf5087382)에서 퇴역, 관문이 특징 층의 상태 칸을 다시
// 읽지 않아 두 판독이 어긋날 일이 없다.
const ARG_VALUE: Readonly<Record<string, Readonly<Record<string, string>>>> = {};

function valueWord(name: string, value: unknown): string | null {
  return typeof value === 'string' && Object.hasOwn(ARG_VALUE, name) && Object.hasOwn(ARG_VALUE[name], value) ? ARG_VALUE[name][value] : null;
}

/**
 * 사유 한 개 → 화면 말. `{인자}` 는 같은 이름의 인자로 채운다(없는 인자는 그 자리를 비우지 않고 "인자 없음"으로 드러낸다).
 * 글자에 쓰지 않은 인자는 툴팁 문장 뒤에 `이름표 값` 으로 붙는다(`machine` 은 소유 이름으로).
 */
/** 계획기 조건 문자열(미진입 행의 빠진 조건)을 찾는 소유 — 관문 사슬 · 판단 층 중재 · 미진입 · 진입 · 데스크 순. */
export const CONDITION_OWNERS = ['gate', 'arbitration', 'no_trade', 'entry', 'desk'] as const;

/**
 * 조건 문자열 한 개(`CODE` · `CODE{…}` · `CODE: 설명` · `CODE{…}: 설명` — 러너 계획기 · 관문이 쓰는 모양) → 화면 말 + 툴팁. 글자는 사전 말,
 * 생산자 설명(콜론 뒤 — 진단 문장이라 영어일 수 있다)과 원 코드는 툴팁. 사전에 없거나 형식 밖이면 원문 그대로 `known: false`.
 */
export function conditionView(text: string, owners: readonly string[] = CONDITION_OWNERS): { text: string; tip: string; known: boolean } {
  const m = /^\s*([A-Z][A-Z0-9_]*(?:\{[^{}]*\})?)\s*(?::\s*([\s\S]*))?$/.exec(text);
  const head = m?.[1] ?? text.trim();
  const tail = m?.[2]?.trim() || null;
  const ref = parseReasonText(head);
  const t = ref === null ? null : reasonTerm(ref, owners);
  if (t === null || !t.known) return { text, tip: `용어집에 아직 없는 조건 — 생산자 원문 ${text}`, known: false };
  const tip = [t.detail, tail, `원 코드 ${ref?.code ?? head}`].filter((x): x is string => x !== null && x !== '').join(' · ');
  return { text: t.text, tip, known: true };
}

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
    // The nested reason gets its siblings without this argument itself (no reason renders inside its own cause).
    const siblings = Object.fromEntries(Object.entries(args).filter(([key]) => key !== name));
    const word = valueWord(name, args[name]);
    if (word !== null) return word;
    const [t, ok] = argText(types.get(name) ?? 'text', args[name], siblings);
    if (!ok) complete = false;
    return t;
  });
  const rest = Object.entries(args)
    .filter(([name, v]) => !used.has(name) && v !== null && v !== undefined)
    .map(([name, v]) => {
      const value =
        name === 'machine' && typeof v === 'string' ? (ownerName(v) ?? v) : (valueWord(name, v) ?? argText(types.get(name) ?? 'text', v)[0]);
      return Object.hasOwn(ARG_LABEL, name) ? `${ARG_LABEL[name]} ${value}` : value;
    });
  const detail = [entry.detail, ...rest].filter((x): x is string => x !== null && x !== '').join(' · ') || null;
  return { text, code: ref.code, known: true, complete, detail, entry };
}

