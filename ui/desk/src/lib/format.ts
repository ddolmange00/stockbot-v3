/**
 * 표시 형식만 담당한다 — 값을 만들거나 판정하지 않는다.
 * 시각은 KST(Asia/Seoul) 기준으로 적고, 계산은 받은 시각과 브라우저 시계의 차이(경과)뿐이다.
 */

const KST = 'Asia/Seoul';
const ET = 'America/New_York';

const timeKst = new Intl.DateTimeFormat('ko-KR', {
  timeZone: KST,
  hour: '2-digit',
  minute: '2-digit',
  second: '2-digit',
  hourCycle: 'h23',
});
const timeEt = new Intl.DateTimeFormat('en-US', {
  timeZone: ET,
  hour: '2-digit',
  minute: '2-digit',
  second: '2-digit',
  hourCycle: 'h23',
});
const dateKst = new Intl.DateTimeFormat('en-CA', { timeZone: KST, year: 'numeric', month: '2-digit', day: '2-digit' });
const dateTimeKst = new Intl.DateTimeFormat('ko-KR', {
  timeZone: KST,
  month: '2-digit',
  day: '2-digit',
  hour: '2-digit',
  minute: '2-digit',
  second: '2-digit',
  hourCycle: 'h23',
});

function parts(fmt: Intl.DateTimeFormat, date: Date): string {
  const p = fmt.formatToParts(date);
  const pick = (t: Intl.DateTimeFormatPartTypes) => p.find((x) => x.type === t)?.value ?? '';
  return `${pick('hour')}:${pick('minute')}:${pick('second')}`;
}

/** 오늘(KST)이 아니면 날짜까지: "09.22 23:10:00". */
export function kstStamp(iso: string, now: number = Date.now()): string {
  const d = new Date(iso);
  if (kstDay(d.getTime()) === kstDay(now)) return parts(timeKst, d);
  const p = dateTimeKst.formatToParts(d);
  const pick = (t: Intl.DateTimeFormatPartTypes) => p.find((x) => x.type === t)?.value ?? '';
  return `${pick('month')}.${pick('day')} ${pick('hour')}:${pick('minute')}:${pick('second')}`;
}

/** 분 단위 KST 시각 "23:10" — 오늘(KST)이 아니면 "09.22 23:10". */
export function kstHm(iso: string, now: number = Date.now()): string {
  const d = new Date(iso);
  const p = dateTimeKst.formatToParts(d);
  const pick = (t: Intl.DateTimeFormatPartTypes) => p.find((x) => x.type === t)?.value ?? '';
  const hm = `${pick('hour')}:${pick('minute')}`;
  return kstDay(d.getTime()) === kstDay(now) ? hm : `${pick('month')}.${pick('day')} ${hm}`;
}

/** 일봉 거래일 "YYYY-MM-DD" → "09.22"(시각 변환 없음 — 날짜 이름표일 뿐). */
export function tradeDay(date: string): string {
  return `${date.slice(5, 7)}.${date.slice(8, 10)}`;
}

/**
 * 세션 이름 — 백엔드 달력 상태 코드(ui.market_session.v1 `state`: PRE_OPEN·OPEN_AUCTION·REGULAR·CLOSE_AUCTION·AFTER_HOURS·
 * CLOSED·HALTED)를 한국어로. `short` = 칩의 짧은 이름표, 그 밖은 풀이용 이름. 모르는 값은 원문 그대로(판정·추정 없음).
 */
const SESSION_LABEL: Record<'KR' | 'US', Record<string, string>> = {
  KR: { PRE_OPEN: '장전', OPEN_AUCTION: '시가호가', REGULAR: '정규', CLOSE_AUCTION: '종가호가', AFTER_HOURS: '장후', CLOSED: '마감', HALTED: '정지' },
  US: { PRE_OPEN: '프리', OPEN_AUCTION: '시가호가', REGULAR: '정규', CLOSE_AUCTION: '종가호가', AFTER_HOURS: '애프터', CLOSED: '마감', HALTED: '정지' },
};
const SESSION_NAME: Record<'KR' | 'US', Record<string, string>> = {
  KR: {
    PRE_OPEN: '장전 시간외',
    OPEN_AUCTION: '시가 동시호가',
    REGULAR: '정규장',
    CLOSE_AUCTION: '종가 동시호가',
    AFTER_HOURS: '장후 시간외',
    CLOSED: '장 닫힘',
    HALTED: '거래 정지',
  },
  US: {
    PRE_OPEN: '프리마켓',
    OPEN_AUCTION: '시가 동시호가',
    REGULAR: '정규장',
    CLOSE_AUCTION: '종가 동시호가',
    AFTER_HOURS: '애프터마켓',
    CLOSED: '장 닫힘',
    HALTED: '거래 정지',
  },
};

export function sessionLabel(market: 'KR' | 'US', state: string, short = true): string {
  const labels = (short ? SESSION_LABEL : SESSION_NAME)[market];
  return Object.hasOwn(labels, state) ? labels[state] : state;
}

/** KST 날짜 "YYYY-MM-DD" — 스플래시의 "같은 날 재실행" 판정용. */
export function kstDay(ms: number = Date.now()): string {
  return dateKst.format(new Date(ms));
}

const dateEt = new Intl.DateTimeFormat('en-CA', { timeZone: ET, year: 'numeric', month: '2-digit', day: '2-digit' });

/**
 * 그 시장의 현지 날짜 "YYYY-MM-DD"(국장 = KST, 미장 = 뉴욕) — 서버가 하루 실현손익을 묶는 날짜(`runtime::local_date`)와 같다.
 * 미장 한 세션(KST 22:30–05:00)이 KST 두 날짜로 쪼개지지 않는다.
 */
export function marketDay(market: 'KR' | 'US', ms: number = Date.now()): string {
  return (market === 'US' ? dateEt : dateKst).format(new Date(ms));
}

export function clockText(zone: 'KST' | 'ET', ms: number): string {
  const d = new Date(ms);
  return zone === 'KST' ? parts(timeKst, d) : parts(timeEt, d);
}

/** 경과 시간 "42초 전"·"3분 전"·"2시간 전"·"1일 전". 미래 시각(시계 차이)은 "방금". */
export function ago(iso: string, now: number = Date.now()): string {
  const sec = Math.floor((now - Date.parse(iso)) / 1000);
  if (sec < 5) return '방금';
  if (sec < 60) return `${sec}초 전`;
  const min = Math.floor(sec / 60);
  if (min < 60) return `${min}분 전`;
  const hr = Math.floor(min / 60);
  if (hr < 48) return `${hr}시간 전`;
  return `${Math.floor(hr / 24)}일 전`;
}

/** 초 단위 나이(백엔드가 준 값) → "4초"·"3분 12초"·"2시간 5분". 먼저 정수 초로 반올림해 자리올림이 넘치지 않게 한다(59.6 → "1분"). */
export function seconds(sec: number): string {
  const total = Math.round(sec);
  if (total < 60) return `${total}초`;
  const m = Math.floor(total / 60);
  const s = total % 60;
  if (m < 60) return s ? `${m}분 ${s}초` : `${m}분`;
  return `${Math.floor(m / 60)}시간 ${m % 60}분`;
}

const num2 = new Intl.NumberFormat('ko-KR', { minimumFractionDigits: 2, maximumFractionDigits: 2 });

/** 지수·선물·환율 표시값(소수 둘째 자리). 원값은 팝오버에서 그대로 보인다. */
export function level(value: number): string {
  return num2.format(value);
}

/** 부호 붙은 변화량. */
export function signed(value: number): string {
  if (value === 0) return num2.format(0);
  return `${value > 0 ? '+' : '−'}${num2.format(Math.abs(value))}`;
}

/** 등락률(백분율 단위) "+0.48%". */
export function pct(value: number): string {
  return `${signed(value)}%`;
}

/** 방향: 상승 = up(빨강) · 하락 = down(파랑) · 0 = flat. */
export function direction(value: number | null): 'up' | 'down' | 'flat' | null {
  if (value === null) return null;
  if (value > 0) return 'up';
  if (value < 0) return 'down';
  return 'flat';
}
