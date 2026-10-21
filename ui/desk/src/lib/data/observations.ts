/**
 * `ui.runtime_observations.v1` — Rust 러너가 틱마다 보지만 커밋에는 남기지 않는 값(정합 4 — 유니버스 제외 · 추가 매수 차단 ·
 * 에스컬레이션 · 주목 구간 · 건너뛴 초안 · 모의 계좌 메모 · 국장 하한 · 생산자 거부)의 타입과 런타임 가드.
 * 생산자 = `stock-surface` `GET /api/v1/runtime/observations?market=KR|US[&days=N]`(요청 때 판독 — `surface_http/runtime/observations.rs`,
 * 기록 = 러너 `runner_observations.v1` Arrow IPC 스트림, `runner_observations.rs`).
 *
 * 규칙
 * - `now.add_blocks` · `now.escalations` 는 러너가 마지막으로 적은 "지금 집합"이다. 빈 배열 = 러너가 "없음"을 적음, null = 읽은 기간에
 *   한 번도 적지 않음(모름) — 가드는 null 을 빈 목록으로 바꾸지 않는다.
 * - 행은 러너의 말 그대로(코드 · 원문). 화면은 판정·점수를 만들지 않는다.
 */
import {
  blankReasonRequired,
  has,
  intOrNull,
  list,
  listCut,
  type ListCut,
  obj,
  oneOf,
  opt,
  parseEnvelope,
  str,
  strOrNull,
  timeOrNull,
  type Envelope,
} from './guard';

export const OBSERVATIONS_SCHEMA = 'ui.runtime_observations.v1';

const MARKETS = ['KR', 'US'] as const;

/** 러너 관측 행 하나(서버 `row_json`). */
export interface ObservationRow {
  at: string | null;
  tick_seq: number | null;
  kind: string;
  market: string | null;
  session: string | null;
  account: string | null;
  instrument: string | null;
  name: string | null;
  subject: string | null;
  /** 러너 사유 코드(`;` 로 나눈 것) — 없으면 빈 목록. */
  codes: string[];
  detail: string | null;
}

export interface ObservationsNow {
  /** null = 읽은 기간에 러너가 집합을 한 번도 적지 않음(모름) · [] = 없음. */
  add_blocks: ObservationRow[] | null;
  escalations: ObservationRow[] | null;
  universe_excluded: ObservationRow[];
  skipped_drafts: ObservationRow[];
  focus: ObservationRow[];
  /** 브로커 계좌(모의 · 실거래)의 계획 메모 · 신규 위험 준비 전(de B5 — 실거래 계좌도 모의 계좌처럼 계획한다). */
  accounts: ObservationRow[];
  refusals: ObservationRow[];
  floors: ObservationRow[];
}

export interface ObservationsData {
  market: (typeof MARKETS)[number];
  session: string | null;
  /** 러너 상태 디렉터리가 없거나 기록이 없으면 null(사유 = blank_reason). */
  now: ObservationsNow | null;
  recent: ObservationRow[];
  /** 기록기의 쓰기 실패 계수(마지막 RECORDER 행) — 실패가 없었으면 null. */
  recorder: { at: string | null; counts: Record<string, unknown> | null } | null;
  read: { files: number; truncated: number; unreadable: { file: string; reason: string }[] };
  blank_reason: string | null;
  /** 응답 1MB 상한으로 잘린 목록(`<키>_truncated` · `<키>_total_count`) — 화면은 "전체 n 중 m"을 보인다(없으면 없음). */
  cuts?: ListCut[];
}

export type ObservationsEnvelope = Envelope<typeof OBSERVATIONS_SCHEMA, ObservationsData>;

function parseRow(value: unknown, path: string): ObservationRow {
  const o = obj(value, path);
  const codes = opt(o, 'codes');
  return {
    at: timeOrNull(has(o, 'at', path), `${path}.at`),
    tick_seq: intOrNull(has(o, 'tick_seq', path), `${path}.tick_seq`),
    kind: str(has(o, 'kind', path), `${path}.kind`),
    market: strOrNull(has(o, 'market', path), `${path}.market`),
    session: strOrNull(has(o, 'session', path), `${path}.session`),
    account: strOrNull(has(o, 'account', path), `${path}.account`),
    instrument: strOrNull(has(o, 'instrument', path), `${path}.instrument`),
    name: strOrNull(opt(o, 'name'), `${path}.name`),
    subject: strOrNull(has(o, 'subject', path), `${path}.subject`),
    codes: codes === null || codes === undefined ? [] : list(codes, `${path}.codes`, (v, p) => str(v, p)),
    detail: strOrNull(has(o, 'detail', path), `${path}.detail`),
  };
}

const rows = (value: unknown, path: string): ObservationRow[] => list(value, path, parseRow);
const rowsOrNull = (value: unknown, path: string): ObservationRow[] | null => (value === null ? null : rows(value, path));

export function parseObservations(raw: unknown): ObservationsEnvelope {
  return parseEnvelope(raw, OBSERVATIONS_SCHEMA, (value, path) => {
    const o = obj(value, path);
    const nowRaw = has(o, 'now', path);
    const np = `${path}.now`;
    const n = nowRaw === null ? null : obj(nowRaw, np);
    const rp = `${path}.read`;
    const r = obj(has(o, 'read', path), rp);
    const rec = has(o, 'recorder', path);
    const cuts: ListCut[] = [];
    const lengthOf = (v: unknown) => (Array.isArray(v) ? v.length : 0);
    if (n !== null) {
      for (const key of ['add_blocks', 'escalations', 'universe_excluded', 'skipped_drafts', 'focus', 'accounts', 'refusals', 'floors']) {
        listCut(n, key, np, lengthOf(n[key]), cuts);
      }
    }
    listCut(o, 'recent', path, lengthOf(o.recent), cuts);
    return {
      market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
      session: strOrNull(has(o, 'session', path), `${path}.session`),
      now: n === null ? null : {
        add_blocks: rowsOrNull(has(n, 'add_blocks', np), `${np}.add_blocks`),
        escalations: rowsOrNull(has(n, 'escalations', np), `${np}.escalations`),
        universe_excluded: rows(has(n, 'universe_excluded', np), `${np}.universe_excluded`),
        skipped_drafts: rows(has(n, 'skipped_drafts', np), `${np}.skipped_drafts`),
        focus: rows(has(n, 'focus', np), `${np}.focus`),
        accounts: rows(has(n, 'accounts', np), `${np}.accounts`),
        refusals: rows(has(n, 'refusals', np), `${np}.refusals`),
        floors: rows(has(n, 'floors', np), `${np}.floors`),
      },
      recent: rows(has(o, 'recent', path), `${path}.recent`),
      recorder: rec === null ? null : (() => {
        const ro = obj(rec, `${path}.recorder`);
        const counts = opt(ro, 'counts');
        return {
          at: timeOrNull(has(ro, 'at', `${path}.recorder`), `${path}.recorder.at`),
          counts: counts !== null && typeof counts === 'object' && !Array.isArray(counts) ? (counts as Record<string, unknown>) : null,
        };
      })(),
      read: {
        files: intOrNull(has(r, 'files', rp), `${rp}.files`) ?? 0,
        truncated: intOrNull(has(r, 'truncated', rp), `${rp}.truncated`) ?? 0,
        unreadable: list(has(r, 'unreadable', rp), `${rp}.unreadable`, (v, p) => {
          const u = obj(v, p);
          return { file: str(has(u, 'file', p), `${p}.file`), reason: str(has(u, 'reason', p), `${p}.reason`) };
        }),
      },
      blank_reason: blankReasonRequired(o, path),
      ...(cuts.length ? { cuts } : {}),
    };
  });
}
