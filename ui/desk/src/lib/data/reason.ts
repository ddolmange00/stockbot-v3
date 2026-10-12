/**
 * SB-52 사유 형식(ec 2026-10-13, 문서 docs/research/2026-10-13-blank-reason-gaps.md §0) — `blank_reason` · `<필드>_blank_reason`
 * 값이 문자열(과도기 그대로 유효) 또는 객체 `{code, text, …}` 가 된다. 응답 입구(`parseEnvelope`)에서 사유 키 전부를 사람이 읽는
 * 문장으로 한 번 바꿔, 가드 917곳은 그대로 문자열을 읽는다.
 * - 객체는 `text` 가 있으면 그 문장, 없으면 코드별 칸으로 문장을 만든다(ERROR: source·message·at · STALE: as_of ·
 *   NOT_READY: have·need·unit · UNJUDGEABLE: input·quality · NOT_APPLICABLE: 칸 없음).
 * - 사유 키에 문자열·객체·null 밖의 값, 또는 code 없는 객체가 오면 계약 위반(ContractError) — 화면이 짐작하지 않는다.
 */
import { fail, type Obj } from './guard';

export const REASON_CODES = ['ERROR', 'STALE', 'NOT_READY', 'UNJUDGEABLE', 'NOT_APPLICABLE'] as const;

const REASON_KEY = /(^|_)blank_reason$/;

const s = (v: unknown): string | null => (typeof v === 'string' && v !== '' ? v : typeof v === 'number' ? String(v) : null);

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

/** 트리 전체에서 사유 키의 객체 값을 문장으로 바꾼 사본(문자열·null 은 그대로). */
export function normalizeReasons(value: unknown, path = '$'): unknown {
  if (Array.isArray(value)) return value.map((v, i) => normalizeReasons(v, `${path}[${i}]`));
  if (value === null || typeof value !== 'object') return value;
  const out: Obj = {};
  for (const [k, v] of Object.entries(value as Obj)) {
    const p = `${path}.${k}`;
    if (REASON_KEY.test(k) && v !== null && typeof v === 'object') {
      if (Array.isArray(v)) fail(p, '사유 문자열 또는 {code, text}', v);
      out[k] = reasonSentence(v as Obj, p);
    } else {
      out[k] = normalizeReasons(v, p);
    }
  }
  return out;
}
