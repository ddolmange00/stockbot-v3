/**
 * SB-52 사유 형식(ec 2026-10-13, 문서 docs/research/2026-10-13-blank-reason-gaps.md §0) — `blank_reason` · `<필드>_blank_reason`
 * 값이 문자열(과도기 그대로 유효) 또는 객체 `{code, text, …}` 가 된다. 응답 입구(`parseEnvelope`)에서 사유 키 전부를 사람이 읽는
 * 문장으로 한 번 바꿔, 가드 917곳은 그대로 문자열을 읽는다.
 * - 객체는 `text` 가 있으면 그 문장, 없으면 코드별 칸으로 문장을 만든다(ERROR: source·message·at · STALE: as_of ·
 *   NOT_READY: have·need·unit · UNJUDGEABLE: input·quality · NOT_APPLICABLE: 칸 없음).
 * - 사유 사전(리드 46 2026-10-13, P-01 크기): 백엔드 `blank::intern_reasons` 가 두 번 이상 나오는 사유 객체를 데이터 맨 위
 *   `reason_dict` 에 한 번만 두고 칸에는 `{ref: "r1"}` 만 남긴다. `ref` 는 가장 가까운 바깥 객체의 사전 항목으로 풀고,
 *   풀고 난 사본에서 `reason_dict` 는 뺀다(가드는 사전을 보지 않는다).
 * - 사유 키에 문자열·객체·null 밖의 값, code 없는 객체, 사전에 없는 ref 가 오면 계약 위반(ContractError) — 화면이 짐작하지 않는다.
 */
import { fail, type Obj } from './guard';

export const REASON_CODES = ['ERROR', 'STALE', 'NOT_READY', 'UNJUDGEABLE', 'NOT_APPLICABLE'] as const;

const REASON_KEY = /(^|_)blank_reason$/;

/** 사유 사전 키(백엔드 `blank::REASON_DICT`). */
export const REASON_DICT = 'reason_dict';

const s = (v: unknown): string | null => (typeof v === 'string' && v !== '' ? v : typeof v === 'number' ? String(v) : null);

const isObj = (v: unknown): v is Obj => v !== null && typeof v === 'object' && !Array.isArray(v);

/** 사유 객체 하나 → 문장. */
export function reasonSentence(o: Obj, path: string): string {
  const code = o.code;
  if (typeof code !== 'string' || code === '') fail(`${path}.code`, '사유 코드 문자열', code);
  const text = s(o.text);
  if (text) return text;
  switch (code) {
    case 'ERROR':
      return ['오류', s(o.source), s(o.message), s(o.at)].filter(Boolean).join(' — ');
    case 'STALE':
      return `지연 — 마지막 값 ${s(o.as_of) ?? '시각 없음'}`;
    case 'NOT_READY': {
      const [have, need] = [s(o.have), s(o.need)];
      return have !== null && need !== null ? `준비 중 — ${have}/${need}${s(o.unit) ?? ''}` : '준비 중';
    }
    case 'UNJUDGEABLE':
      return ['판정 불가', [s(o.input), s(o.quality)].filter(Boolean).join(' ')].filter(Boolean).join(' — ');
    case 'NOT_APPLICABLE':
      return '해당 없음';
    default:
      return `원천 사유 ${code}`;
  }
}

/** 지금 칸에 닿는 사유 사전(가장 가까운 바깥 객체의 것)과 그 경로. */
type Dict = { entries: Obj; path: string };

/** 사유 칸 하나(객체) → 문장. `{ref}` 는 사전 항목으로 푼다 — 항목은 사유 자체이지 다른 ref 가 아니다. */
function reasonCell(v: Obj, path: string, dict: Dict | null): string {
  const keys = Object.keys(v);
  if (keys.length !== 1 || keys[0] !== 'ref') return reasonSentence(v, path);
  const id = v.ref;
  const entry = typeof id === 'string' && dict !== null && Object.hasOwn(dict.entries, id) ? dict.entries[id] : undefined;
  if (typeof entry === 'string' && entry !== '') return entry;
  if (!isObj(entry) || Object.hasOwn(entry, 'ref')) fail(`${path}.ref`, `사유 사전(${REASON_DICT})에 있는 사유`, id);
  return reasonSentence(entry, `${dict?.path}.${id}`);
}

function walk(value: unknown, path: string, dict: Dict | null): unknown {
  if (Array.isArray(value)) return value.map((v, i) => walk(v, `${path}[${i}]`, dict));
  if (!isObj(value)) return value;
  let scope = dict;
  if (Object.hasOwn(value, REASON_DICT)) {
    const d = value[REASON_DICT];
    if (!isObj(d)) fail(`${path}.${REASON_DICT}`, '사유 사전 객체', d);
    scope = { entries: d, path: `${path}.${REASON_DICT}` };
  }
  const out: Obj = {};
  for (const [k, v] of Object.entries(value)) {
    if (k === REASON_DICT) continue;
    const p = `${path}.${k}`;
    if (REASON_KEY.test(k) && v !== null && typeof v === 'object') {
      if (Array.isArray(v)) fail(p, '사유 문자열 또는 {code, text}', v);
      out[k] = reasonCell(v as Obj, p, scope);
    } else {
      out[k] = walk(v, p, scope);
    }
  }
  return out;
}

/** 트리 전체에서 사유 키의 객체 값(사전 ref 포함)을 문장으로 바꾼 사본(문자열·null 은 그대로, `reason_dict` 는 뺀다). */
export function normalizeReasons(value: unknown, path = '$'): unknown {
  return walk(value, path, null);
}
