/**
 * `ui.alert_mutes.v1` — DESK-1018 §3.4 C11 알림 센터의 종목 × 단계 끄기(③④만). 생산자 = `stock-surface`
 * `GET|POST /api/v1/alerts/mutes`(`surface_http/alert_mute.rs` — 데스크가 가진 기록 하나, 쓰는 쪽은 데스크 서버뿐).
 *
 * 규칙
 * - 주문 능력 없음: 끄기는 화면이 ③④ 알림 줄을 '끈 알림' 아래로 접는 것뿐이다. 보유 보호 · 보유 사건(①②)은 서버가 거절한다.
 * - 쓰기 확인은 운영 명령 문과 같다: 같은 출처 · JSON · `X-Desk-Token`(이 모델 GET 이 준다) · 운영자 사용자의 브라우저. 저절로 다시 보내지 않는다.
 * - 기록을 못 읽으면 서버는 아무것도 끄지 않는다(알림 피드가 그 사실을 한 줄로 말한다).
 */
import { has, list, num, obj, oneOf, parseEnvelope, str, strOrNull, timeOrNull, type Envelope } from './guard';
import { requestJson, type Result } from './http';

export const ALERT_MUTES_SCHEMA = 'ui.alert_mutes.v1';
export const ALERT_MUTES_PATH = '/api/v1/alerts/mutes';

const MARKETS = ['KR', 'US'] as const;
const LEDGER_STATUSES = ['OK', 'MISSING', 'UNREADABLE'] as const;
const ANSWERS = ['MUTED', 'UNMUTED'] as const;

export interface AlertMute {
  market: 'KR' | 'US';
  symbol: string;
  name: string | null;
  name_blank_reason: string | null;
  tier: number;
  actor: string;
  at: string | null;
  note: string | null;
}

export interface AlertMutesData {
  csrf_token: string;
  ledger: { status: (typeof LEDGER_STATUSES)[number]; blank_reason: string | null };
  mutes: AlertMute[];
  row_defects: { table: string; key: string; reason: string }[];
  answer: (typeof ANSWERS)[number] | null;
  limits: { tiers: number[]; retain_days: number; row_cap: number; active_max: number; note_max_chars: number };
}

export type AlertMutesEnvelope = Envelope<typeof ALERT_MUTES_SCHEMA, AlertMutesData>;

export function parseAlertMutes(raw: unknown): AlertMutesEnvelope {
  return parseEnvelope(raw, ALERT_MUTES_SCHEMA, (value, path) => {
    const o = obj(value, path);
    const lo = obj(has(o, 'ledger', path), `${path}.ledger`);
    const li = obj(has(o, 'limits', path), `${path}.limits`);
    const answer = has(o, 'answer', path);
    return {
      csrf_token: str(has(o, 'csrf_token', path), `${path}.csrf_token`),
      ledger: {
        status: oneOf(has(lo, 'status', `${path}.ledger`), `${path}.ledger.status`, LEDGER_STATUSES),
        blank_reason: strOrNull(has(lo, 'blank_reason', `${path}.ledger`), `${path}.ledger.blank_reason`),
      },
      mutes: list(has(o, 'mutes', path), `${path}.mutes`, (v, p) => {
        const m = obj(v, p);
        return {
          market: oneOf(has(m, 'market', p), `${p}.market`, MARKETS),
          symbol: str(has(m, 'symbol', p), `${p}.symbol`),
          name: strOrNull(has(m, 'name', p), `${p}.name`),
          name_blank_reason: strOrNull(m.name_blank_reason ?? null, `${p}.name_blank_reason`),
          tier: num(has(m, 'tier', p), `${p}.tier`),
          actor: str(has(m, 'actor', p), `${p}.actor`),
          at: timeOrNull(has(m, 'at', p), `${p}.at`),
          note: strOrNull(has(m, 'note', p), `${p}.note`),
        };
      }),
      row_defects: list(has(o, 'row_defects', path), `${path}.row_defects`, (v, p) => {
        const r = obj(v, p);
        return { table: str(has(r, 'table', p), `${p}.table`), key: str(has(r, 'key', p), `${p}.key`), reason: str(has(r, 'reason', p), `${p}.reason`) };
      }),
      answer: answer === null ? null : oneOf(answer, `${path}.answer`, ANSWERS),
      limits: {
        tiers: list(has(li, 'tiers', `${path}.limits`), `${path}.limits.tiers`, (v, p) => num(v, p)),
        retain_days: num(has(li, 'retain_days', `${path}.limits`), `${path}.limits.retain_days`),
        row_cap: num(has(li, 'row_cap', `${path}.limits`), `${path}.limits.row_cap`),
        active_max: num(has(li, 'active_max', `${path}.limits`), `${path}.limits.active_max`),
        note_max_chars: num(has(li, 'note_max_chars', `${path}.limits`), `${path}.limits.note_max_chars`),
      },
    };
  });
}

/** 끈 알림 목록(두 시장 한 문서). */
export function fetchAlertMutes(): Promise<Result<AlertMutesEnvelope>> {
  return requestJson(ALERT_MUTES_PATH, { method: 'GET' }, parseAlertMutes);
}

/** 끄기 · 다시 켜기 한 번 — 서버가 ③④ 만 받는다(①② = `ALERT_MUTE_TIER_PROTECTED`). */
export function postAlertMute(
  token: string,
  ask: { market: 'KR' | 'US'; symbol: string; tier: number; action: 'MUTE' | 'UNMUTE'; note?: string },
): Promise<Result<AlertMutesEnvelope>> {
  return requestJson(ALERT_MUTES_PATH, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'X-Desk-Token': token },
    body: JSON.stringify(ask),
  }, parseAlertMutes);
}

/** 이 단계는 끌 수 있는가(서버 `limits.tiers` — 화면은 그 목록만 본다). */
export function mutable(tier: number, limits: AlertMutesData['limits'] | null): boolean {
  return (limits?.tiers ?? [3, 4]).includes(tier);
}
