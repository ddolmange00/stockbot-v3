/**
 * 계좌(§5.5 · §20 `ui.account.v1`)의 표시 형식 — 값·판정은 만들지 않는다.
 * 하는 일은 셋뿐이다: 10진 문자열을 통화 최소 단위(원 = 정수 · USD = 소수 둘째 자리)로 반올림해 적기, 분수 비율(0.0486)을
 * 백분율 글자(+4.86%)로 적기, 보기(국장·미장·합산)에 맞는 행 고르기. 원값은 툴팁으로 그대로 보인다.
 */
import { decimalDirection, decimalText } from '../auto/view';
import type { AccountData, AccountMarket, Fill, Holding, PeriodKey } from '../../data/stage6';

export type AccountView = AccountMarket | 'ALL';

const PLAIN = /^([+-]?)(\d+)(?:\.(\d+))?$/;

/** 10진 문자열을 소수 `places` 자리로 반올림(절반은 위로 — 표시 전용). 지수 표기 등 다른 모양은 null(호출자가 원문을 보인다). */
export function roundDecimal(value: string, places: number): string | null {
  const m = PLAIN.exec(value);
  if (!m) return null;
  const [, sign, whole, fraction = ''] = m;
  const padded = fraction.padEnd(places + 1, '0');
  const kept = padded.slice(0, places);
  const next = padded.charCodeAt(places) - 48;
  let digits = `${whole}${kept}`.replace(/^0+(?=\d)/, '');
  if (next >= 5) {
    // 문자열 자리올림(부동소수 없음).
    const out = digits.split('');
    let i = out.length - 1;
    while (i >= 0) {
      if (out[i] === '9') {
        out[i] = '0';
        i -= 1;
      } else {
        out[i] = String.fromCharCode(out[i].charCodeAt(0) + 1);
        break;
      }
    }
    digits = (i < 0 ? '1' : '') + out.join('');
  }
  const intPart = places ? digits.slice(0, digits.length - places) || '0' : digits;
  const fracPart = places ? digits.slice(digits.length - places).padStart(places, '0') : '';
  const zero = /^0*$/.test(intPart + fracPart);
  return `${sign === '-' && !zero ? '-' : ''}${intPart.replace(/^0+(?=\d)/, '')}${places ? `.${fracPart}` : ''}`;
}

/** 통화의 최소 표시 단위. */
function placesOf(currency: string | null): number {
  return currency === 'KRW' ? 0 : 2;
}

/** 금액 한 칸 — 통화 최소 단위로 반올림한 자릿수 표기 + 단위. 원문이 다른 모양이면 원문 그대로. */
export function amountText(value: string | null, currency: string | null, empty = '—'): string {
  if (value === null) return empty;
  const rounded = roundDecimal(value, placesOf(currency));
  const body = rounded === null ? value : decimalText(rounded);
  const unit = currency === 'KRW' ? '원' : currency ? ` ${currency}` : '';
  return `${body}${unit}`;
}

/** 부호 붙은 금액(손익). */
export function signedAmount(value: string | null, currency: string | null, empty = '—'): string {
  if (value === null) return empty;
  const text = amountText(value, currency, empty);
  const dir = decimalDirection(value);
  return dir === 'up' ? `+${text}` : text;
}

/** 수량·가격 — 반올림 없이 자릿수 구분만(원문이 다른 모양이면 원문). */
export function plainText(value: string | null, empty = '—'): string {
  if (value === null) return empty;
  return PLAIN.test(value) ? decimalText(value) : value;
}

/** 분수 비율(0.0486) → 백분율 글자(+4.86%). 원문이 다른 모양이면 원문 그대로. */
export function fracPct(value: string | null, empty = '—'): string {
  if (value === null) return empty;
  const m = PLAIN.exec(value);
  if (!m) return value;
  const [, sign, whole, fraction = ''] = m;
  // ×100 = 소수점 두 자리 오른쪽으로(문자열 이동).
  const f = fraction.padEnd(2, '0');
  const shifted = `${sign}${whole}${f.slice(0, 2)}${f.length > 2 ? `.${f.slice(2)}` : ''}`;
  const rounded = roundDecimal(shifted, 2) ?? shifted;
  const dir = decimalDirection(value);
  const text = decimalText(rounded.replace(/^-/, ''));
  return `${dir === 'up' ? '+' : dir === 'down' ? '−' : ''}${text}%`;
}

export { decimalDirection };

/** 보기에 맞는 보유 행(국장·미장 = 그 시장 블록, 합산 = 두 시장 + 시장 밖 행). null = 서버가 모른다고 한 상태. */
export function holdingsOf(data: AccountData, view: AccountView): Holding[] | null {
  if (view !== 'ALL') return data.markets[view].holdings;
  const kr = data.markets.KR.holdings;
  const us = data.markets.US.holdings;
  if (kr === null && us === null) return null;
  return [...(kr ?? []), ...(us ?? []), ...data.other_holdings];
}

/** 보기 + 기간에 맞는 체결 — 기간 창(시작·끝 날짜)은 서버가 그 시장 현지 날짜로 준 값을 쓴다. */
export function fillsOf(data: AccountData, view: AccountView, period: PeriodKey | 'all'): Fill[] {
  return data.fills.filter((f) => {
    if (view !== 'ALL' && f.market !== view) return false;
    if (period === 'all') return true;
    if (f.market === null || f.local_date === null) return false;
    const window = data.markets[f.market].realized.periods?.[period];
    if (!window) return false;
    return f.local_date >= window.start && f.local_date <= window.through;
  });
}

export const PERIOD_WORD: Record<PeriodKey | 'all', string> = {
  all: '전체',
  today: '오늘',
  week: '이번 주',
  month: '이번 달',
  year: '올해',
};

export const VIEW_WORD: Record<AccountView, string> = { KR: '국장', US: '미장', ALL: '합산(환산 명시)' };
