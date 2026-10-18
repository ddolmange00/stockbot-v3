/**
 * `ui.alert_feed.v1` 견본 — Rust 표면(`surface_http/runtime/alert_feed.rs`)의 답 모양 그대로(손으로 쓴 견본). Rust 골든이 생기면 그 파일로
 * 바꾼다 — 그 전까지 접기 · 순서 · 상한은 `alert_feed.rs` 단위 테스트가 고정한다.
 * 국장 = ① 보호 매도 제출 1 · 체결 ×3 접힘 · ② TP1 절반 손절선 · 악재 공시 · 실적 D-1 · ③ 진입 무장 · 후보 탈락 · ④ 관심 공시, 원천 한 줄 읽지 못함.
 * 미장 = ② TP1 절반 손절선 · ③ 진입 무장 · 후보 탈락 · ④ 관심 공시(8-K) · 실적 일정 원천 없음 공백 — Rust 골든 세계
 * (`tests/surface_alert_feed.rs`: 미장 실행 경로가 없어 ① 없음)와 같은 깊이.
 */
const NOT_APPLICABLE = (text: string) => ({ code: 'NOT_APPLICABLE', text });

type Over = Record<string, unknown>;

/** 한 줄(서버 `row_json` 모양) — 기본은 보유 로트 줄, `over` 로 칸을 바꾼다. */
function row(kind: string, tier: number, tierCode: string, state: string, at: string, text: string, over: Over = {}) {
  const base: Record<string, unknown> = {
    key: `${kind}:KR:005930:${state}`,
    tier,
    tier_code: tierCode,
    kind,
    state,
    market: 'KR',
    instrument_id: 'KR:005930',
    symbol: '005930',
    name: '삼성전자',
    account_id: 'shadow-kr',
    at,
    at_basis: 'FILL_OCCURRED',
    observed_at: at,
    text,
    cause: 'PROTECTIVE_STOP',
    strategy: null,
    strategy_blank_reason: NOT_APPLICABLE('후보 줄이 아님 — 전략 이름은 후보 알림에만'),
    detail: null,
    detail_blank_reason: NOT_APPLICABLE('러너가 따로 남긴 말이 없는 사건'),
    source: { kind: 'execution.sqlite fills', id: state },
    link: { drawer: 'runtimePosition', id: 'shadow-kr:lot-kr-1' },
  };
  return { ...base, ...over };
}

function group(members: Record<string, unknown>[], muted = false) {
  const head = members[0];
  const last = members[0].at as string;
  const oldest = members[members.length - 1];
  const first = oldest.at as string;
  return {
    key: `${head.kind as string}:${head.market as string}:${(head.symbol as string | null) ?? (head.instrument_id as string)}@${oldest.state as string}`,
    tier: head.tier,
    tier_code: head.tier_code,
    kind: head.kind,
    market: head.market,
    symbol: head.symbol,
    count: members.length,
    first_at: first,
    last_at: last,
    muted,
    members,
  };
}

const PLACED = row('PROTECTIVE_SELL_PLACED', 1, 'HOLDING_PROTECTION', 'ord-kr-9', '2026-10-16T01:20:05.000000Z', '보호 매도 제출 · 30주 · 시장가', {
  at_basis: 'ORDER_SUBMITTED',
  observed_at: null,
  observed_at_blank_reason: NOT_APPLICABLE('execd 가 제출 시각을 기록한 행 — 따로 저장된 관측 시각 없음'),
  source: { kind: 'execution.sqlite orders', id: 'ord-kr-9' },
});

const FILLS = [
  row('PROTECTIVE_SELL_FILLED', 1, 'HOLDING_PROTECTION', 'fill-kr-9c', '2026-10-16T01:20:41.000000Z', '보호 매도 체결 · 5주 @ 71200'),
  row('PROTECTIVE_SELL_FILLED', 1, 'HOLDING_PROTECTION', 'fill-kr-9b', '2026-10-16T01:20:12.000000Z', '보호 매도 체결 · 15주 @ 71300'),
  row('PROTECTIVE_SELL_FILLED', 1, 'HOLDING_PROTECTION', 'fill-kr-9a', '2026-10-16T01:20:06.000000Z', '보호 매도 체결 · 10주 @ 71300'),
];

const TP1 = row('TP1_HALF_STOP_SET', 2, 'HOLDING_EVENT', 'pm:lot-kr-2:PM_TP1_GUARD_SET:1760576400000000000', '2026-10-16T01:00:00.000000Z', 'TP1 도달 — 절반 수량의 손절선이 TP1 아래에 생김(닿아도 팔지 않음)', {
  key: 'TP1_HALF_STOP_SET:KR:000660:pm:lot-kr-2:PM_TP1_GUARD_SET:1760576400000000000',
  instrument_id: 'KR:000660',
  symbol: '000660',
  name: 'SK하이닉스',
  at_basis: 'PM_DECISION',
  observed_at: null,
  observed_at_blank_reason: NOT_APPLICABLE('러너가 결정한 그 틱에 기록한 사실 — 따로 저장된 관측 시각 없음'),
  cause: 'PM_TP1_GUARD_SET',
  source: { kind: 'runtime.sqlite decision_tape_link', id: 'pm:lot-kr-2:PM_TP1_GUARD_SET:1760576400000000000' },
  link: { drawer: 'runtimePosition', id: 'shadow-kr:lot-kr-2' },
});

const ADVERSE = row('ADVERSE_FILING', 2, 'HOLDING_EVENT', '20261016000123', '2026-10-15T23:40:00.000000Z', '악재 공시 · 유상증자결정', {
  key: 'ADVERSE_FILING:KR:000660:20261016000123',
  instrument_id: null,
  instrument_id_blank_reason: NOT_APPLICABLE('종목 기호로 읽은 행(공시 목록 · 실적 일정) — 러너 종목 id 없음'),
  symbol: '000660',
  name: 'SK하이닉스',
  account_id: null,
  account_id_blank_reason: NOT_APPLICABLE('계좌 행이 아님 — 후보 · 공시 · 일정'),
  at_basis: 'FILING_LISTED',
  cause: null,
  cause_blank_reason: NOT_APPLICABLE('러너 관리 원인 코드가 없는 사건'),
  source: { kind: 'lake dart_filings', id: '20261016000123' },
  link: { drawer: 'symbol', id: '000660' },
});

const EARNINGS = row('EARNINGS_D1', 2, 'HOLDING_EVENT', '2026-10-17', '2026-10-15T15:00:00.000000Z', '실적 발표 예정 2026-10-17 — 지난 정기공시 주기로 잡은 날', {
  key: 'EARNINGS_D1:KR:005930:2026-10-17',
  instrument_id: null,
  instrument_id_blank_reason: NOT_APPLICABLE('종목 기호로 읽은 행(공시 목록 · 실적 일정) — 러너 종목 id 없음'),
  account_id: null,
  account_id_blank_reason: NOT_APPLICABLE('계좌 행이 아님 — 후보 · 공시 · 일정'),
  at_basis: 'SCHEDULE_DAY',
  observed_at: null,
  observed_at_blank_reason: NOT_APPLICABLE('일정 파일에서 계산한 날 — 관측 시각 없음'),
  cause: null,
  cause_blank_reason: NOT_APPLICABLE('러너 관리 원인 코드가 없는 사건'),
  source: { kind: 'data/state kr_earnings_calendar', id: '005930@2026-10-17' },
  link: { drawer: 'symbol', id: '005930' },
});

const CANDIDATE = 'KR:035720:S04_SWING_BREAKOUT@1.2.0:D1_BREAKOUT:DAYS:1';
const ARMED = row('CANDIDATE_ARMED', 3, 'CANDIDATE', `entry-arm:${CANDIDATE}@1760577300000000000`, '2026-10-16T01:15:00.000000Z', '진입 무장 — 조건이 맞아 방아쇠만 남음', {
  strategy: 'S04_SWING_BREAKOUT',
  strategy_blank_reason: null,
  key: `CANDIDATE_ARMED:KR:035720:entry-arm:${CANDIDATE}@1760577300000000000`,
  instrument_id: 'KR:035720',
  symbol: '035720',
  name: '카카오',
  account_id: null,
  account_id_blank_reason: NOT_APPLICABLE('계좌 행이 아님 — 후보 · 공시 · 일정'),
  at_basis: 'CANDIDATE_DECISION',
  observed_at: null,
  observed_at_blank_reason: NOT_APPLICABLE('러너가 결정한 그 틱에 기록한 사실 — 따로 저장된 관측 시각 없음'),
  cause: null,
  cause_blank_reason: NOT_APPLICABLE('러너 관리 원인 코드가 없는 사건'),
  source: { kind: 'runtime.sqlite decision_tape_link', id: `entry-arm:${CANDIDATE}@1760577300000000000` },
  link: { drawer: 'runtimeCandidate', id: CANDIDATE },
});

const DROPPED_ID = 'KR:051910:S04_SWING_BREAKOUT@1.2.0:D1_BREAKOUT:DAYS:1';
const DROPPED = row('CANDIDATE_DROPPED', 3, 'CANDIDATE', `${DROPPED_ID}@1760490000000000000`, '2026-10-15T01:00:00.000000Z', '후보 탈락', {
  strategy: 'S04_SWING_BREAKOUT',
  strategy_blank_reason: null,
  key: `CANDIDATE_DROPPED:KR:051910:${DROPPED_ID}@1760490000000000000`,
  instrument_id: 'KR:051910',
  symbol: '051910',
  name: 'LG화학',
  account_id: null,
  account_id_blank_reason: NOT_APPLICABLE('계좌 행이 아님 — 후보 · 공시 · 일정'),
  at_basis: 'CANDIDATE_CLOSED',
  observed_at: null,
  observed_at_blank_reason: NOT_APPLICABLE('러너가 결정한 그 틱에 기록한 사실 — 따로 저장된 관측 시각 없음'),
  cause: 'STRUCTURE_LOST',
  source: { kind: 'runtime.sqlite candidate_record', id: DROPPED_ID },
  link: { drawer: 'runtimeCandidate', id: DROPPED_ID },
});

const FILING = row('FILING', 4, 'INTEREST', '20261016000456', '2026-10-16T00:30:00.000000Z', '공시 · 최대주주변경', {
  key: 'FILING:KR:035420:20261016000456',
  instrument_id: null,
  instrument_id_blank_reason: NOT_APPLICABLE('종목 기호로 읽은 행(공시 목록 · 실적 일정) — 러너 종목 id 없음'),
  symbol: '035420',
  name: 'NAVER',
  account_id: null,
  account_id_blank_reason: NOT_APPLICABLE('계좌 행이 아님 — 후보 · 공시 · 일정'),
  at_basis: 'FILING_LISTED',
  cause: null,
  cause_blank_reason: NOT_APPLICABLE('러너 관리 원인 코드가 없는 사건'),
  source: { kind: 'lake dart_filings', id: '20261016000456' },
  link: { drawer: 'symbol', id: '035420' },
});

const GAPS = [
  { field: 'NEWS_BURST', code: 'NEWS_BURST_RULE', reason: '뉴스 급증 알림 — 급증으로 볼 기준이 아직 없음', owed_by: '급증 판정 문턱 [U] 미선언(DESK-1018 §6.1 에 값 없음)' },
  { field: 'PRICE_LEVEL', code: 'PRICE_LEVEL_C10', reason: '가격 레벨 알림 — 관심 목록이 생기면 켜짐', owed_by: 'C10 관심 목록 · T3.7 — 관심 종목의 레벨 계약, 완료봉 확인' },
  {
    field: 'candidate_lists',
    code: 'CANDIDATE_LISTS_T1_3',
    reason: '후보 · 워치 변화 — 지금은 러너 후보 기록으로 알림, 세 목록이 생기면 그 변화로',
    owed_by: 'T1.3 등록부 runner_candidate_lists.v1 병합 뒤 candidate_rows 교체',
  },
];

const count = (rank: number, groups: number, rows: number, muted = 0) => ({ rank, groups, rows, cut: 0, muted });

const kr = {
  market: 'KR',
  window_days: 7,
  fold_window_sec: 600,
  tier_row_cap: 100,
  counts: {
    HOLDING_PROTECTION: count(1, 2, 4),
    HOLDING_EVENT: count(2, 3, 3),
    CANDIDATE: count(3, 2, 2),
    INTEREST: count(4, 1, 1, 1),
  },
  newest_at: '2026-10-16T01:20:41.000000Z',
  groups: [
    group(FILLS),
    group([PLACED]),
    group([TP1]),
    group([ADVERSE]),
    group([EARNINGS]),
    group([ARMED]),
    group([DROPPED]),
    // C11: 이 관심 종목의 ④ 를 꺼 둠 — 서버가 보내고 표시하며 센다(빼지 않음).
    group([FILING], true),
  ],
  sources: [
    { name: 'runner_heartbeat', status: 'OK', blank_reason: null },
    { name: 'execution_orders', status: 'OK', blank_reason: null },
    { name: 'runtime_records', status: 'OK', blank_reason: null },
    {
      name: 'runner_observations',
      status: 'MISSING',
      blank_reason: '러너 관측 기록 파일 없음 — 시나리오 개정 알림 없음(기록기가 아직 쓰지 않았거나 이 러너가 아님)',
    },
    { name: 'earnings_calendar', status: 'OK', blank_reason: null },
    { name: 'interest_requests', status: 'OK', blank_reason: null },
    {
      name: 'sell_slots',
      status: 'PARTIAL',
      blank_reason: '매수 1호가를 모르는 보유 1건 — 그 손절선 근처 상태는 그대로 둠(005930 배포 설정을 읽지 못해 호가 허용 시간을 모름 — 매수 1호가를 쓰지 않음)',
    },
    { name: 'dart_filings', status: 'OK', blank_reason: null },
    { name: 'alert_mutes', status: 'OK', blank_reason: null },
  ],
  gaps: GAPS,
  row_defects: [],
  blank_reason: null,
};

/** 미장 줄 — 국장 견본 줄의 칸을 미장 값으로. */
const US_ROW = (over: Over) => ({ market: 'US', account_id: null, account_id_blank_reason: NOT_APPLICABLE('계좌 행이 아님 — 후보 · 공시 · 일정'), ...over });

const US_TP1 = row('TP1_HALF_STOP_SET', 2, 'HOLDING_EVENT', 'pm:lot-us-1:PM_TP1_GUARD_SET:1699985600000000040', '2023-11-14T18:13:20.000000040Z', 'TP1 도달 — 절반 수량의 손절선이 TP1 아래에 생김(닿아도 팔지 않음)', {
  key: 'TP1_HALF_STOP_SET:US:AAPL:pm:lot-us-1:PM_TP1_GUARD_SET:1699985600000000040',
  market: 'US',
  instrument_id: 'US:AAPL',
  symbol: 'AAPL',
  name: 'Apple Inc.',
  account_id: 'US-ACCT-1',
  at_basis: 'PM_DECISION',
  observed_at: null,
  observed_at_blank_reason: NOT_APPLICABLE('러너가 결정한 그 틱에 기록한 사실 — 따로 저장된 관측 시각 없음'),
  cause: 'PM_TP1_GUARD_SET',
  source: { kind: 'runtime.sqlite decision_tape_link', id: 'pm:lot-us-1:PM_TP1_GUARD_SET:1699985600000000040' },
  link: { drawer: 'runtimePosition', id: 'US-ACCT-1:lot-us-1' },
});

const US_CANDIDATE = 'US:MSFT:W01@1.0.0:base-1:DAYS:1';
const US_ARMED = row('CANDIDATE_ARMED', 3, 'CANDIDATE', `entry-arm:${US_CANDIDATE}@1699978400000000040`, '2023-11-14T16:13:20.000000040Z', '진입 무장 — 조건이 맞아 방아쇠만 남음', US_ROW({
  key: `CANDIDATE_ARMED:US:MSFT:entry-arm:${US_CANDIDATE}@1699978400000000040`,
  instrument_id: 'US:MSFT',
  symbol: 'MSFT',
  name: 'Microsoft Corporation',
  at_basis: 'CANDIDATE_DECISION',
  observed_at: null,
  observed_at_blank_reason: NOT_APPLICABLE('러너가 결정한 그 틱에 기록한 사실 — 따로 저장된 관측 시각 없음'),
  cause: null,
  cause_blank_reason: NOT_APPLICABLE('러너 관리 원인 코드가 없는 사건'),
  strategy: 'W01',
  strategy_blank_reason: null,
  source: { kind: 'runtime.sqlite decision_tape_link', id: `entry-arm:${US_CANDIDATE}@1699978400000000040` },
  link: { drawer: 'runtimeCandidate', id: US_CANDIDATE },
}));

const US_DROPPED_ID = 'US:AMZN:W01@1.0.0:base-1:DAYS:1';
const US_DROPPED = row('CANDIDATE_DROPPED', 3, 'CANDIDATE', `${US_DROPPED_ID}@1699985600000000030`, '2023-11-14T18:13:20.000000030Z', '후보 탈락', US_ROW({
  key: `CANDIDATE_DROPPED:US:AMZN:${US_DROPPED_ID}@1699985600000000030`,
  instrument_id: 'US:AMZN',
  symbol: 'AMZN',
  name: 'Amazon.com, Inc.',
  at_basis: 'CANDIDATE_CLOSED',
  observed_at: null,
  observed_at_blank_reason: NOT_APPLICABLE('러너가 결정한 그 틱에 기록한 사실 — 따로 저장된 관측 시각 없음'),
  cause: 'STRUCTURE_LOST',
  strategy: 'W01',
  strategy_blank_reason: null,
  source: { kind: 'runtime.sqlite candidate_record', id: US_DROPPED_ID },
  link: { drawer: 'runtimeCandidate', id: US_DROPPED_ID },
}));

const US_FILING = row('FILING', 4, 'INTEREST', '0000789019-23-000123', '2023-11-14T19:13:20.000000000Z', '공시 · 8-K:3.02', US_ROW({
  key: 'FILING:US:MSFT:0000789019-23-000123',
  instrument_id: null,
  instrument_id_blank_reason: NOT_APPLICABLE('종목 기호로 읽은 행(공시 목록 · 실적 일정) — 러너 종목 id 없음'),
  symbol: 'MSFT',
  name: 'Microsoft Corporation',
  at_basis: 'FILING_ACCEPTED',
  observed_at: '2023-11-14T20:13:20.000000000Z',
  cause: null,
  cause_blank_reason: NOT_APPLICABLE('러너 관리 원인 코드가 없는 사건'),
  source: { kind: 'lake sec_filings', id: '0000789019-23-000123' },
  link: { drawer: 'symbol', id: 'MSFT' },
}));

const us = {
  market: 'US',
  window_days: 7,
  fold_window_sec: 600,
  tier_row_cap: 100,
  counts: {
    HOLDING_PROTECTION: count(1, 0, 0),
    HOLDING_EVENT: count(2, 1, 1),
    CANDIDATE: count(3, 2, 2),
    INTEREST: count(4, 1, 1),
  },
  newest_at: '2023-11-14T19:13:20.000000000Z',
  groups: [group([US_TP1]), group([US_DROPPED]), group([US_ARMED]), group([US_FILING])],
  sources: [
    { name: 'runner_heartbeat', status: 'OK', blank_reason: null },
    { name: 'execution_orders', status: 'OK', blank_reason: null },
    { name: 'runtime_records', status: 'OK', blank_reason: null },
    { name: 'runner_observations', status: 'MISSING', blank_reason: '러너 관측 기록 파일 없음 — 시나리오 개정 알림 없음(기록기가 아직 쓰지 않았거나 이 러너가 아님)' },
    { name: 'earnings_calendar', status: 'NOT_APPLICABLE', blank_reason: '미장 실적 발표 일정을 받아 오는 곳이 아직 없음' },
    { name: 'interest_requests', status: 'OK', blank_reason: null },
    {
      name: 'sell_slots',
      status: 'PARTIAL',
      blank_reason: '매수 1호가를 모르는 보유 1건 — 그 손절선 근처 상태는 그대로 둠(AAPL 배포 설정을 읽지 못해 호가 허용 시간을 모름 — 매수 1호가를 쓰지 않음)',
    },
    { name: 'sec_filings', status: 'OK', blank_reason: null },
    { name: 'alert_mutes', status: 'OK', blank_reason: null },
  ],
  gaps: [
    ...GAPS,
    { field: 'EARNINGS_D1', code: 'US_EARNINGS_SOURCE', reason: '미장 실적일 알림 — 미장 실적 발표 일정을 받아 오는 곳이 아직 없음', owed_by: '보유 일정 실적 축: 미장 실적 발표 일정 생산자 없음' },
  ],
  row_defects: [],
  blank_reason: null,
};

export const ALERT_FEED = {
  kr: { data: kr, files: [] },
  us: { data: us, files: [] },
};
