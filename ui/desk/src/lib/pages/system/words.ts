/**
 * 시스템 화면의 말 — 러너 경보 근거(원장 `evidence` 문자열) · 판단 입력 축 id 를 트레이더가 읽는 한국어로 옮긴다(2026-10-26 정민님:
 * 폰 화면에 코드·영어·개발자 글 금지). 값은 서버 문자열에서 읽은 그대로(관측값 · 기준값 · 횟수 · 종목 코드) — 판정을 새로 만들지 않는다.
 * 읽지 못한 모양은 코드 대신 중립 이름("기타 경보" · "기타 입력")으로 둔다.
 */
import { say } from '../../glossary';

// ── 러너 경보(`ui.runtime_health.v1 alerts[].evidence`) ──

/** SLA 지표 이름 — `sla:<지표>:observed=<n>:budget=<n>` 의 지표. 단위는 꼬리(_NS 시간 · _BYTES 크기 · 그 밖 횟수). */
const SLA_NAME: Readonly<Record<string, string>> = {
  HOST_STEP_P99_NS: '러너 한 박자 처리 시간(느린 1%)',
  HOST_STEP_P95_NS: '러너 한 박자 처리 시간(느린 5%)',
  REACTION_P99_NS: '반응 시간(느린 1%)',
  REACTION_P95_NS: '반응 시간(느린 5%)',
  RSS_BYTES: '러너 메모리 사용',
  PRIVATE_COMMIT_BYTES: '러너 메모리 확보량',
  WAL_BYTES: '장부 쓰기 기록 크기',
  EXECUTION_DEADLINE_MISSES: '주문 처리 시한 넘김',
  PM_DEADLINE_MISSES: '보유 관리 시한 넘김',
  RECONCILE_DIVERGENCES: '증권사 잔고 대조 불일치',
  RESTARTS: '러너 재시작',
};

/** 지표 값 → 화면 글: 시간은 ms · 초, 크기는 MB · GB(1024 단위), 그 밖은 횟수. */
export function slaValue(metric: string, raw: number): string {
  if (metric.endsWith('_NS')) {
    const ms = raw / 1e6;
    if (ms >= 1000) return `${Number((ms / 1000).toFixed(1))}초`;
    return `${ms >= 10 ? Math.round(ms) : Number(ms.toFixed(1))}ms`;
  }
  if (metric.endsWith('_BYTES')) {
    const mb = raw / 1024 / 1024;
    if (mb >= 1024) return `${Number((mb / 1024).toFixed(1))}GB`;
    return `${Math.round(mb)}MB`;
  }
  return `${raw}회`;
}

interface Sla {
  metric: string;
  observed: number | null;
  budget: number | null;
}

function parseSla(text: string): Sla | null {
  const m = /^sla:([A-Z0-9_]+)((?::[a-z_]+=-?\d+(?:\.\d+)?)*)$/.exec(text);
  if (!m) return null;
  const kv = new Map<string, number>();
  for (const part of m[2].split(':').filter(Boolean)) {
    const [k, v] = part.split('=');
    kv.set(k, Number(v));
  }
  return { metric: m[1], observed: kv.get('observed') ?? null, budget: kv.get('budget') ?? null };
}

const LANE_WORD: Readonly<Record<string, string>> = { KR: '국장', US: '미장' };
const SIDE_WORD: Readonly<Record<string, string>> = { buy: '매수', sell: '매도' };

/** `paper_manual:<레인>=<측>:<종목>:<전략>@<판>:…#<레인>,…` → 모의 계좌 수동 주문 목록. */
function parsePaperManual(text: string): { lane: string; orders: string[] } | null {
  const m = /^paper_manual:([A-Z]+)-PAPER-\d+=(.+)$/.exec(text);
  if (!m) return null;
  const orders = m[2]
    .split(',')
    .map((leg) => /^(buy|sell):([A-Z0-9.]+):([A-Z0-9_]+)@/.exec(leg))
    .filter((x): x is RegExpExecArray => x !== null)
    .map((x) => `${SIDE_WORD[x[1]]} ${x[2]} ${say('strategy', x[3], '')}`.trim());
  return orders.length ? { lane: LANE_WORD[m[1]] ?? '', orders } : null;
}

export interface AlertWords {
  /** 무엇의 경보인지 한 줄. */
  title: string;
  /** 마지막 관측 · 기준(있을 때). */
  detail: string | null;
  /** 근거를 펼쳤을 때의 줄 — 주문 목록(SLA 경보는 범위가 한 줄에 들어가 없음). */
  lines: string[];
  /** 위 줄로 옮기지 않은 근거 수(측정 표본 등). */
  rest: number;
}

/** 경보 한 건의 근거(원장 evidence) → 화면 말. 첫 근거가 무엇의 경보인지 정한다. */
export function alertWords(evidence: unknown): AlertWords {
  const texts = Array.isArray(evidence) ? evidence.filter((x): x is string => typeof x === 'string') : typeof evidence === 'string' ? [evidence] : [];
  const lead = texts[0] ?? '';
  const sla = parseSla(lead);
  if (sla) {
    const name = SLA_NAME[sla.metric] ?? '러너 성능 기준 넘음';
    const budget = sla.budget !== null ? slaValue(sla.metric, sla.budget) : null;
    // 원장 근거의 순서는 시각 순이 아니다 — 한 값을 "마지막"이라 하지 않고 관측값의 범위(가장 작음 ~ 가장 큼)를 적는다.
    const seen = texts
      .map(parseSla)
      .filter((x): x is Sla & { observed: number } => x !== null && x.metric === sla.metric && x.observed !== null)
      .map((x) => x.observed);
    const lo = seen.length ? Math.min(...seen) : null;
    const hi = seen.length ? Math.max(...seen) : null;
    const range = lo === null || hi === null ? null : lo === hi ? slaValue(sla.metric, lo) : `${slaValue(sla.metric, lo)} ~ ${slaValue(sla.metric, hi)}`;
    const detail = range !== null ? `${range}${budget !== null ? ` — 기준 ${budget}` : ''}` : budget !== null ? `기준 ${budget} 넘음` : null;
    return { title: name, detail, lines: [], rest: 0 };
  }
  const paper = parsePaperManual(lead);
  if (paper) {
    return {
      title: `${paper.lane ? `${paper.lane} ` : ''}모의 계좌 수동 주문 ${paper.orders.length}건`,
      detail: paper.orders.length > 1 ? `${paper.orders[0]} 외 ${paper.orders.length - 1}건` : paper.orders[0],
      lines: paper.orders,
      rest: texts.length - 1,
    };
  }
  return { title: '기타 경보', detail: null, lines: [], rest: texts.length };
}

// ── 판단 입력 축(`data_completeness` 리포트 axes[].id) ──

const AXIS_NAME: Readonly<Record<string, string>> = {
  'deploy.live_tape': '실시간 체결 시세',
  'deploy.quotes': '실시간 호가',
  'runtime.entry_inputs': '진입 판단 입력',
  'runtime.manage_inputs': '보유 관리 입력',
  'runtime.scenario_coordinates': '셋업 가격 좌표',
  'runtime.tape_age': '시세 지연 측정',
  'scan.kr_breadth': '국장 오른·내린 종목 수',
  'scan.kr_credit_funds': '국장 신용잔고·예탁금',
  'scan.kr_d1_board': '국장 전 종목 일봉',
  'scan.kr_disclosures': '국장 공시',
  'scan.kr_fear_greed_daily': '국장 공포·탐욕 지수',
  'scan.kr_kis_observe': '국장 증권사 시세 관측',
  'scan.kr_ksd_schedule': '국장 예탁원 일정',
  'scan.kr_m1': '국장 1분봉',
  'scan.kr_market_daily_close': '국장 지수 종가',
  'scan.kr_market_session': '국장 장 운영 시간',
  'scan.kr_options_breadth_close': '국장 옵션 종가 지표',
  'scan.kr_rates': '국장 금리',
  'scan.kr_symbol_estimates': '국장 종목 실적 추정',
  'scan.us_breadth': '미장 오른·내린 종목 수',
  'scan.us_cot': '미장 선물 포지션 보고',
  'scan.us_d1_cross_section': '미장 전 종목 일봉',
  'scan.us_d1_runner_universe': '미장 급등 후보군 일봉',
  'scan.us_kis_observe': '미장 증권사 시세 관측',
  'scan.us_m1': '미장 1분봉',
  'scan.us_rights': '미장 권리 일정',
  'scan.us_symbol_rankings': '미장 종목 순위',
  'scenario.kr_runner_discovery': '국장 급등 후보 발굴',
  'scenario.us_runner_discovery': '미장 급등 후보 발굴',
};

/** `pkg.` · `runtime.` 뒤의 능력 이름 — 봉 주기 · 구조 · 등급. */
const CAPABILITY_NAME: Readonly<Record<string, string>> = {
  'OHLCV.W1': '주봉',
  'OHLCV.D1': '일봉',
  'OHLCV.H1': '1시간봉',
  'OHLCV.M30': '30분봉',
  'OHLCV.M15': '15분봉',
  'OHLCV.M5': '5분봉',
  'OHLCV.M1': '1분봉',
  'STRUCTURE.ZONES': '지지·저항대',
  'STRUCTURE.BREAKOUT': '돌파 구조',
  'SESSION.ACTIVITY': '장중 거래 활발도',
  'SECTOR_RS.MAP': '섹터 상대강도',
  'HIDDEN_GEM.GRADE': '꿀종목 등급',
};

/** 축 id → 화면 이름. `pkg.` = 전략이 요구한 입력(저장소에서), `runtime.` = 러너가 실제로 쓴 기록. */
export function axisName(id: string | null): string {
  if (!id) return '이름 없는 입력';
  const direct = AXIS_NAME[id];
  if (direct) return direct;
  const m = /^(pkg|runtime)\.(.+)$/.exec(id);
  if (m && CAPABILITY_NAME[m[2]]) return `${CAPABILITY_NAME[m[2]]}${m[1] === 'pkg' ? ' — 전략 입력' : ' — 러너 기록'}`;
  return '기타 입력';
}

// ── 서버 문장 · 날짜 묶음 ──

/** 서버 문장이 한국어일 때만 — 영어 원문 · 명령줄 안내 · 파일 경로 문장은 화면에 내지 않는다. */
export function koreanOnly(text: string | null | undefined): string | null {
  return text && /[가-힣]/.test(text) && !/--[a-z]|[A-Za-z]:\\|\\[A-Za-z_]+\\/.test(text) ? text : null;
}

/**
 * 폰 화면의 서버 문장에 남은 개발 이름 → 말(2026-10-26 폰 점검: "runtime.sqlite" · "runner_alerts" · "alert_event" ·
 * "stockctl packages activate" · "operator:dashboard" · "D1 파티션에 커밋된 세대" · "timeout"). 사람 말은 그대로 두고 아는 이름만 바꾼다 — 원인을 새로 짓지 않는다.
 * 괄호 안이 개발 이름뿐이면 괄호째 뺀다("러너 기록(runtime.sqlite)" → "러너 기록"). 바뀌면 원문을 `raw` 로(툴팁용).
 */
const DEV_WORD: readonly (readonly [RegExp, string])[] = [
  [/<state>\/runtime\.sqlite/g, '러너 기록 파일'],
  [/\bstockctl packages activate\b/g, '배포 세트 켜기'],
  [/\boperator:dashboard\b/g, '운영자(데스크 화면)'],
  [/\brunner_alerts\b/g, '러너 경보 기록'],
  [/\balert_event\b/g, '알림 기록'],
  [/\bruntime\.sqlite\b/g, '러너 기록'],
  [/D1 파티션에 커밋된 세대가 없음/g, '일봉 저장 기록이 없음'],
  [/\btimeout\b/g, '시간 초과'],
  // 킬 해제 사유 코드(러너 제어 판독, 10-26 폰 점검 "해제 — ACCOUNT_OPEN") — 기록 없음과 같은 계좌 개설 상태(용어집 killState).
  [/^ACCOUNT_OPEN$/, '계좌 개설 상태'],
];

export function systemWords(text: string | null | undefined): { text: string; raw: string | null } {
  if (!text) return { text: text ?? '', raw: null };
  // 괄호 안이 점 · 밑줄 · 쌍점 · 경로가 든 개발 이름 하나뿐일 때만(원천 이름 "(KIS)" · "(FINRA)" 은 그대로).
  let s = text.replace(/\(\s*(?=[^)]*[._:/<])[A-Za-z_<>][\w.:<>/-]*\s*\)/g, '');
  for (const [re, word] of DEV_WORD) s = s.replace(re, word);
  s = s.replace(/\s{2,}/g, ' ').trim();
  return s === text ? { text, raw: null } : { text: s, raw: text };
}

/** "2026-10-20" → "10.20". */
export function md(date: string): string {
  return `${date.slice(5, 7)}.${date.slice(8, 10)}`;
}

export interface DayRun<T> {
  /** "10.20" 또는 "10.20~10.24 5일". */
  label: string;
  value: T;
}

/** 날짜 순으로 이어진 같은 값의 날을 한 줄로 묶는다(날짜 오름차순으로 정렬해서). */
export function dayRuns<T>(days: readonly { date: string; value: T }[], same: (a: T, b: T) => boolean = (a, b) => a === b): DayRun<T>[] {
  const sorted = [...days].sort((a, b) => a.date.localeCompare(b.date));
  const out: { from: string; to: string; n: number; value: T }[] = [];
  for (const d of sorted) {
    const last = out.at(-1);
    if (last && same(last.value, d.value)) {
      last.to = d.date;
      last.n += 1;
    } else out.push({ from: d.date, to: d.date, n: 1, value: d.value });
  }
  return out.map((r) => ({ label: r.n > 1 ? `${md(r.from)}~${md(r.to)} ${r.n}일` : md(r.from), value: r.value }));
}
