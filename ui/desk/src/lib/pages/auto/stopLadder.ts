/**
 * 진입가 E · 무효선 X · 하드 손절 H 를 한 사다리로(정민님 2026-10-13 "무효선 손절선 차이도 명확히 해라", 근거 STRATEGY §4-1 표).
 * 값은 러너 시나리오 그대로 — X = `structure_floor`, H = `stop`(X/H 모형의 하드 손절). 새 가격을 계산하지 않는다. 두 가격 사이의
 * 간격(원·%)만 잰다(서버 10진 문자열끼리의 정확한 뺄셈, % 는 위쪽 가격 대비 소수 한 자리 버림).
 */

/** 이름과 한 줄 설명 — 화면 고정 문장(리드 46 전달, STRATEGY §4-1 274–280행). */
export const STOP_LINES = {
// 화면 이름은 트레이더 말만(정민님 10-26 — 코드 글자 E · X · H 를 화면에서 뺌). 키(E · X · H)는 코드 안에서만.
  E: { name: '진입가', note: '봇 셋업의 진입 가격' },
  X: {
    name: '무효선 — 종가 기준',
    note: '이 자리를 종가로 깨면 셋업이 틀린 것. 장중에 잠깐 밑으로 내려가는 건 봐줌. 국장은 종가 단일가 직전 가격, 미장은 마감 5분 전 가격으로 판정해서 그날 청산(평단 아래면 손절, 위면 익절·본절).',
  },
  H: {
    name: '손절선 — 장중 즉시',
    note: '무효선보다 한 단계 아래(무효선 − 0.5 ATR). 장중에 여기 닿으면 종가를 기다리지 않고 바로 청산(급락·갭 방어). 진입 수량은 이 선까지의 손실로 정한다(평단 − 손절선 = 한 번에 잃는 금액).',
  },
} as const;

/** 진입 전에도 둘 다 쓰인다(툴팁 한 줄). */
export const BEFORE_ENTRY = '진입 전에도: 무효선을 종가로 깨거나 손절선에 닿으면 후보가 무효화된다';

export interface LadderStep {
  key: 'E' | 'X' | 'H';
  name: string;
  note: string;
  /** 서버 10진 문자열 — 없으면 null. */
  price: string | null;
}

export interface LadderGap {
  /** 위 · 아래 단계. */
  from: 'E' | 'X';
  to: 'X' | 'H';
  /** 원(10진 문자열, 정확) · 위쪽 가격 대비 % — 한쪽이라도 없으면 null. */
  amount: string | null;
  pct: string | null;
}

/** 10진 문자열 a − b (정확, 자릿수는 큰 쪽) — 형식이 아니면 null. */
export function subDecimal(a: string, b: string): string | null {
  const re = /^-?\d+(\.\d+)?$/;
  if (!re.test(a) || !re.test(b)) return null;
  const scale = Math.max((a.split('.')[1] ?? '').length, (b.split('.')[1] ?? '').length);
  const big = (v: string) => {
    const [w, f = ''] = v.replace('-', '').split('.');
    const n = BigInt(w + f.padEnd(scale, '0'));
    return v.startsWith('-') ? -n : n;
  };
  const d = big(a) - big(b);
  const neg = d < 0n;
  const s = (neg ? -d : d).toString().padStart(scale + 1, '0');
  const body = scale ? `${s.slice(0, -scale)}.${s.slice(-scale)}` : s;
  return `${neg ? '-' : ''}${body}`;
}

function gap(from: LadderStep, to: LadderStep): LadderGap {
  if (from.price === null || to.price === null) return { from: from.key as 'E' | 'X', to: to.key as 'X' | 'H', amount: null, pct: null };
  const amount = subDecimal(from.price, to.price);
  const top = Number(from.price);
  const pct = amount !== null && Number.isFinite(top) && top !== 0 ? `${Math.trunc((Number(amount) / top) * 1000) / 10}%` : null;
  return { from: from.key as 'E' | 'X', to: to.key as 'X' | 'H', amount, pct };
}

/** E → X → H 세 단계와 사이 간격 둘. X 가 없는 모형(옛 시나리오)은 X 칸이 null — 화면이 그렇다고 말한다. */
export function stopLadder(levels: { entry: string | null; x: string | null; h: string | null }): { steps: LadderStep[]; gaps: LadderGap[] } {
  const steps: LadderStep[] = [
    { key: 'E', ...STOP_LINES.E, price: levels.entry },
    { key: 'X', ...STOP_LINES.X, price: levels.x },
    { key: 'H', ...STOP_LINES.H, price: levels.h },
  ];
  return { steps, gaps: [gap(steps[0], steps[1]), gap(steps[1], steps[2])] };
}
