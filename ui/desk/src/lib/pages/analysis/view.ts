/**
 * 종목분석의 화면 계산 — 표시 형식과 배치만 만든다(§19). 값·점수·판정은 만들지 않는다:
 * 레벨 선은 러너가 준 가격(시나리오 진입·손절·목표 · 포지션 평단·손절)을 그대로 옮기고, 이름표는 출처 이름일 뿐이다.
 * 생산자 키의 한국어 이름표는 구조 렌더러(ValueView)의 `labels` 로 준다 — 원 키는 툴팁에 남는다.
 */
import type { Level } from './CandleChart.svelte';
import type { ScenarioCard } from '../../data/instrument';
import type { PositionRow } from '../../data/runtime';
import type { SellSlot } from '../../data/sellSlot';
import { say } from '../../glossary';
import type { EventRow } from '../../data/briefing';
import { decimalText } from '../auto/view';
import { reasonByCode } from '../../reasons.svelte';
import { kstDay } from '../../format';

/** 서버 10진 문자열의 끝 0 을 떼고 자리 묶음(표시 형식만). */
const shown = (v: string): string => decimalText(v.includes('.') ? v.replace(/0+$/, '').replace(/\.$/, '') : v);

/**
 * 시나리오 카드 · 포지션 · 매도 자리 → 차트 레벨(가격이 없는 칸은 선이 없다).
 *
 * 손절선과 걸린 매도의 원천은 매도 자리(`ui.sell_slot.v1`, T2.5 — `slots`) 하나다: 로트마다 수량별 손절선(구조 손절 · TP1 절반 손절,
 * 각 수량), 그 손절선 가까움 가격(흐린 표지), 지켜보는 익절선, 자리를 차지한 매도 주문 하나. 매도 자리에 손절선이 있는 로트는 보유
 * 줄(`ui.runtime_instrument.v1` positions)의 손절 · TP1 guard 선을 그리지 않는다(같은 선을 두 원천에서 두 번 그리지 않게). 매도 자리가
 * 없을 때(`slots` = null — 옛 서버 · 러너 미지정 · 읽기 실패)만 보유 줄의 손절 · guard 선이 대신 선다. 평단 · TP1(guard 전 목표) ·
 * TP2 선(T2 81367459 — 그려지고 기록되지만 닿아도 팔지 않음, 강한 저항대 판단의 대상)은 매도 자리에 없는 값이라 늘 보유 줄에서.
 *
 * 시나리오 카드 선은 한 장만(정민님 10-25 "진입 한 번에 손절만 세 개"): 보유 중이면 카드 선을 긋지 않는다 — 차트의 손절은 그 로트의
 * 실제 손절(매도 자리 · 보유 줄) 하나뿐이고, 진입 계획 A/B/C 의 손절 · 목표가 겹쳐 서지 않는다. 보유가 없으면 시나리오가 있는 첫 카드만.
 */
export function levelsOf(cards: readonly ScenarioCard[], positions: readonly PositionRow[], slots: readonly SellSlot[] | null = null): Level[] {
  const out: Level[] = [];
  const first = cards.find((card) => !!card.candidate.scenario);
  const drawn = positions.length > 0 || !first ? [] : [first];
  for (const card of drawn) {
    const s = card.candidate.scenario;
    if (!s) continue;
    out.push({ key: `${card.slot}:entry`, price: s.entry, label: `${card.slot} 진입 ${decimalText(s.entry)}`, tone: 'entry' });
    if (s.stop) out.push({ key: `${card.slot}:stop`, price: s.stop, label: `${card.slot} 손절 ${decimalText(s.stop)}`, tone: 'stop' });
    if (s.target) out.push({ key: `${card.slot}:target`, price: s.target, label: `${card.slot} 목표 ${decimalText(s.target)}`, tone: 'target' });
  }
  const slotStops = new Set((slots ?? []).flatMap((sl) => sl.stops.map((st) => st.position_id)));
  const slotTp2 = new Set((slots ?? []).flatMap((sl) => sl.take_profits.filter((t) => t.kind === 'TP2').map((t) => t.position_id)));
  for (const p of positions) {
    out.push({ key: `pos:${p.position_id}:avg`, price: p.avg_price, label: `보유 평단 ${decimalText(p.avg_price)}`, tone: 'avg' });
    if (!slotStops.has(p.position_id)) {
      if (p.stop) out.push({ key: `pos:${p.position_id}:stop`, price: p.stop, label: `보유 손절 ${decimalText(p.stop)}`, tone: 'stop' });
      // FLOW-1018 §1-7: 절반 몫의 두 번째 손절선(TP1 guard) — 매도 자리가 없을 때만(있으면 그 `TP1_HALF` 손절선).
      if (p.tp1_guard) out.push({ key: `pos:${p.position_id}:guard`, price: p.tp1_guard.line, label: `TP1 guard ${decimalText(p.tp1_guard.line)} · ${decimalText(p.tp1_guard.qty)}주`, tone: 'stop' });
    }
    if (p.tp_lines?.tp1 && !p.tp1_guard) out.push({ key: `pos:${p.position_id}:tp1`, price: p.tp_lines.tp1, label: `TP1 ${decimalText(p.tp_lines.tp1)}`, tone: 'target' });
    if (p.tp_lines?.tp2 && !slotTp2.has(p.position_id)) out.push({ key: `pos:${p.position_id}:tp2`, price: p.tp_lines.tp2, label: `TP2 ${decimalText(p.tp_lines.tp2)} · 그림만`, tone: 'target' });
  }
  if (slots) out.push(...slotLevels(slots));
  return out;
}

/**
 * 매도 자리의 선(T2.5) — 서버 값 그대로: 손절선(구조 먼저 · TP1 절반 다음, 각 수량 이름표) · 그 손절선 가까움 가격(흐린 표지) · 지켜보는
 * 익절선(`WATCHING` — 걸린 것은 주문 선이 대신) · 자리를 차지한 매도 주문(지정가일 때 — 시장가 보호 청산은 가격이 없어 선이 없다).
 */
export function slotLevels(slots: readonly SellSlot[]): Level[] {
  const out: Level[] = [];
  for (const sl of slots) {
    const stops = [...sl.stops].sort((a, b) => (a.kind === b.kind ? 0 : a.kind === 'STRUCTURE' ? -1 : 1));
    for (const st of stops) {
      const name = say('sellSlotStopKind', st.kind, st.kind);
      out.push({ key: `slot:${st.position_id}:stop:${st.kind}`, price: st.price, label: `${name} ${shown(st.qty)}주 · ${shown(st.price)}`, tone: 'stop' });
      if (st.near_stop) out.push({ key: `slot:${st.position_id}:near:${st.kind}`, price: st.near_stop, label: `${name} 가까움 ${shown(st.near_stop)}`, tone: 'near' });
    }
    for (const tp of sl.take_profits) {
      // 걸렸는지 읽지 못한 선(status null)은 지켜보는 선으로 그리지 않는다.
      if (tp.status !== 'WATCHING') continue;
      out.push({ key: `slot:${tp.position_id}:tp:${tp.kind}`, price: tp.line, label: `${say('sellSlotTpKind', tp.kind, tp.kind)} ${shown(tp.qty_on_touch)}주 · ${shown(tp.line)}`, tone: 'target' });
    }
    const o = sl.order;
    if (o && o.price !== null) {
      const left = o.filled !== '0' ? ` (체결 ${shown(o.filled)}주)` : '';
      out.push({ key: `slot:${sl.account_id}:${o.intent_id}:order`, price: o.price, label: `걸린 매도 · ${say('sellSlotOrderKind', o.kind, o.kind)} ${shown(o.qty)}주${left} · ${shown(o.price)}`, tone: 'resting' });
    }
  }
  return out;
}

/** 레벨 키의 카드 칸(`A:entry` → `A`) — 레벨에 올리면 그 카드를 강조한다. 보유 · 매도 자리 · 계획 선은 카드가 없다. */
export function slotOfLevel(key: string | null): string | null {
  if (key === null || key.startsWith('pos:') || key.startsWith('plan:') || key.startsWith('slot:')) return null;
  return key.split(':')[0] ?? null;
}

/** 생산자 건강(§15 어휘) → 톤(LIVE = 청록 · STALE·PARTIAL = 호박 · 그 밖 = 흐림). */
export function healthTone(health: string | null): 'ok' | 'warn' | 'crit' | 'muted' {
  if (health === 'LIVE') return 'ok';
  if (health === 'STALE' || health === 'PARTIAL' || health === 'PENDING') return 'warn';
  if (health === 'BROKEN') return 'crit';
  return 'muted';
}

/** 분석 정본 근거 구획 이름(생산자 `evidence.sections[].section`) → 화면 이름. 모르면 원문. */
export const EVIDENCE_SECTION_LABEL: Readonly<Record<string, string>> = {
  identity: '기업 정보',
  business: '사업 내용',
  fundamentals: '재무제표',
  disclosures: '공시',
  price_bars: '가격 봉',
  news: '뉴스',
  ownership: '투자자 순매수',
  short: '공매도 잔고',
  consensus: '컨센서스',
  investor_flow: '투자자별 흐름',
  short_flow: '공매도·대차 흐름',
  derived_metrics: '파생 지표',
  governance: '지배구조·자본거래',
  credit_balance: '신용잔고',
  institutional_ownership: '기관 보유',
  earnings_event: '실적 발표 일정',
  us_research: '미국 리서치',
  // 빠진 능력 칸에 원문 그대로 보이던 이름(2026-10-14 실화면 — "industry") — 기업 정보의 빈 칸(생산자 identity_missing).
  industry: '업종 분류',
  sector: '섹터 분류',
  market_cap_krw: '원화 시가총액',
  market_cap_usd: '달러 시가총액',
};

/** 빠진 능력 코드 중 근거 구획 이름이 아닌 것의 소유(레지스트리) — 밸류에이션 공백(리포트) · 피오트로스키 관문(특징 층). */
const MISSING_CAPABILITY_OWNERS = ['report', 'feature'] as const;

/**
 * 기사 정리 표지 `news_purged:<규칙>:count=<N>[:fields=<칸.수,…>]:at=<ISO>` — 보관 기한이 지난 기사를 지운 작업이 분석 문서의
 * `news[]` 등을 비우며 `missing_capabilities` 에 남긴다(네이버 K1 정리 — 운영 문서 677건). `fields` = 정리한 칸과 수(선택 —
 * `news.N,evidence_members.M,news_activity.K`), 한 문서에 표지가 여럿일 수 있다(정리할 때마다 하나). 규칙 → 지운 까닭.
 */
const NEWS_PURGED = /^news_purged:([A-Z0-9_]+):count=(\d+)(?::fields=(\S+?))?:at=(\S+)$/;
const NEWS_PURGE_RULE: Readonly<Record<string, string>> = {
  NAVER_K1_21D: '네이버 약관상 21일 보관 기한 지남',
};

/**
 * 빠진 능력 한 개(분석 생산자 `missing_capabilities`) → 화면 이름과 툴팁. 근거 구획 · 기업 정보 칸 이름이면 그 이름, 기사 정리 표지면
 * 그 문장(원 표지는 툴팁), 아니면 레지스트리 사유(`valuation_completed_close` 등 — G4 2026-10-14). 모두 아니면 '사전에 없는 빠진
 * 능력' 문장과 툴팁의 원 코드(숨기지 않되 본문에 코드를 두지 않음).
 */
export function missingCapability(code: string): { label: string; detail: string | null } {
  const purged = purgeMarker(code);
  if (purged) {
    const why = NEWS_PURGE_RULE[purged.rule] ?? `보관 규칙 ${purged.rule}`;
    const day = purged.ms === null ? purged.at : kstDay(purged.ms);
    // count 0 이고 정리한 칸이 판정 기록(news_activity)뿐이면 기사가 아니라 판정 기록을 정리한 것.
    const onlyActivity = purged.count === 0 && purged.fields.length > 0 && purged.fields.every((f) => f.name === 'news_activity');
    const what = onlyActivity ? '뉴스 판정 기록 정리됨' : `뉴스 기사 ${purged.count}건 정리됨`;
    const fields = purged.fields.length ? ` · 정리한 칸 ${purged.fields.map((f) => `${f.name} ${f.n ?? '—'}`).join(', ')}` : '';
    return { label: `${what} — ${why}(${day})`, detail: `${code}${fields}` };
  }
  const section = EVIDENCE_SECTION_LABEL[code];
  if (section) return { label: section, detail: null };
  const entry = reasonByCode(code, MISSING_CAPABILITY_OWNERS);
  // 사전에 없는 코드는 본문에도 툴팁에도 날것으로 두지 않는다(G2-T3 L6 · FIX-1025 E13).
  return entry ? { label: entry.ko, detail: entry.detail } : { label: '사전에 없는 빠진 능력', detail: '설명이 아직 없는 값' };
}

/** 기사 정리 표지 하나를 읽은 것(형식이 아니면 null). */
function purgeMarker(code: string): { rule: string; count: number; fields: { name: string; n: number | null }[]; at: string; ms: number | null } | null {
  const m = NEWS_PURGED.exec(code);
  if (!m) return null;
  const [, rule, count, fields, at] = m;
  const ms = Date.parse(at);
  return {
    rule,
    count: Number(count),
    fields: (fields ?? '')
      .split(',')
      .filter(Boolean)
      .map((f) => {
        const dot = f.lastIndexOf('.');
        const n = dot > 0 ? Number(f.slice(dot + 1)) : NaN;
        return Number.isFinite(n) ? { name: f.slice(0, dot), n } : { name: f, n: null };
      }),
    at,
    ms: Number.isFinite(ms) ? ms : null,
  };
}

/**
 * 빠진 능력 목록 → 화면 줄들 — 기사 정리 표지가 여럿이면 가장 최근 하나에 '(이전 정리 n번)'을 붙여 한 줄(원 표지 전부는 툴팁),
 * 나머지는 [`missingCapability`] 그대로, 원래 순서.
 */
export function missingCapabilities(codes: readonly string[]): { code: string; label: string; detail: string | null }[] {
  const marks = codes.filter((c) => purgeMarker(c) !== null);
  const newest = marks.reduce<string | null>((best, c) => {
    if (best === null) return c;
    const a = purgeMarker(c)?.ms ?? -Infinity;
    const b = purgeMarker(best)?.ms ?? -Infinity;
    return a > b ? c : best;
  }, null);
  const out: { code: string; label: string; detail: string | null }[] = [];
  for (const code of codes) {
    if (marks.includes(code) && code !== newest) continue;
    const cap = missingCapability(code);
    if (code === newest && marks.length > 1) {
      out.push({ code, label: `${cap.label} (이전 정리 ${marks.length - 1}번)`, detail: marks.join('\n') });
    } else out.push({ code, ...cap });
  }
  return out;
}

/** 생산자 키 이름표(구조 렌더러 `labels`) — 실데이터 정본에 나온 키만. */
export const ANALYSIS_KEY_LABELS: Readonly<Record<string, string>> = {
  as_of: '기준 시각',
  observed_at: '관측 시각',
  source_revision: '원천 리비전',
  price: '가격',
  price_as_of: '가격 시각',
  price_currency: '통화',
  price_session: '가격 세션',
  expected_session: '예상 세션',
  price_status: '가격 상태',
  price_source: '가격 출처',
  regular_close: '정규장 종가',
  provider_asof: '공급자 시각',
  bar_revision: '봉 리비전',
  intraday_bar_revision: '분봉 리비전',
  intraday_interval: '분봉 간격',
  intraday_bar_revisions: '분봉 리비전들',
  foreign_net_buy_krw: '외국인 순매수(원)',
  institution_net_buy_krw: '기관 순매수(원)',
  listed_shares: '상장 주식 수',
  shares_basis: '주식 수 기준',
  paid_in_capital_raw: '자본금 원문',
  face_value: '액면가',
  reference_pbr: '참고 PBR',
  price_revision: '가격 리비전',
  fundamentals_revision: '재무 리비전',
  eps: 'EPS',
  per: 'PER',
  pbr: 'PBR',
  bps: 'BPS',
  shares_outstanding: '발행 주식 수',
  kis_reference_pbr: 'KIS 참고 PBR',
  pbr_reference_deviation_pct: 'PBR 참고치 괴리(%)',
  pbr_reference_mismatch: 'PBR 참고치 불일치',
  net_debt: '순부채',
  interest_coverage: '이자보상배율',
  pbr_source: 'PBR 출처',
  bps_source: 'BPS 출처',
  drawdown: '고점 대비 낙폭',
  lookback_bars: '돌아본 봉 수',
  window_start_date: '창 시작일',
  window_end_date: '창 끝일',
  peak_close: '최고 종가',
  peak_close_date: '최고 종가일',
  peak_high: '최고가',
  peak_high_date: '최고가일',
  drawdown_from_close_pct: '최고 종가 대비(%)',
  drawdown_from_high_pct: '최고가 대비(%)',
  peak_scope: '고점 범위',
  preferred_spread: '우선주 괴리',
  market_cap: '시가총액',
  market_cap_krw: '시가총액(원)',
  market_cap_usd: '시가총액(USD)',
  market_cap_revision: '시총 리비전',
  sector: '섹터',
  sector_rank: '섹터 내 순위',
  sector_peer_count: '섹터 종목 수',
  rank_blank_reason: '순위 공백 사유',
  rank_asof: '순위 기준일',
  blank_reasons: '빈 칸 사유',
  period: '기간',
  period_type: '기간 종류',
  fiscal_year: '회계연도',
  fiscal_quarter: '분기',
  statement_scope: '재무제표 범위',
  currency: '통화',
  unit: '단위',
  coverage: '커버리지',
  proxy_fields: '대리값 칸',
  income_basis: '손익 기준',
  cash_flow_basis: '현금흐름 기준',
  revenue: '매출',
  operating_profit: '영업이익',
  net_income: '순이익',
  total_assets: '자산총계',
  total_liabilities: '부채총계',
  total_equity: '자본총계',
  capital_stock: '자본금',
  operating_cash_flow: '영업현금흐름',
  free_cash_flow: '잉여현금흐름',
  roa_pct: 'ROA(%)',
  debt_ratio_pct: '부채비율(%)',
  current_ratio_pct: '유동비율(%)',
  gross_margin_pct: '매출총이익률(%)',
  revenue_yoy_pct: '매출 전년 대비(%)',
  operating_profit_yoy_pct: '영업이익 전년 대비(%)',
  net_income_yoy_pct: '순이익 전년 대비(%)',
  cash_and_equivalents: '현금성 자산',
  short_term_financial_assets: '단기금융자산',
  short_term_borrowings: '단기차입금',
  bonds_payable: '사채',
  long_term_borrowings: '장기차입금',
  interest_paid: '이자 지급',
  f_score: 'F-점수',
  source: '원천',
  current_period: '이번 기간',
  prior_period: '이전 기간',
  cfo_proxy_used: '영업현금흐름 대리값',
  components: '구성',
  missing_components: '빠진 구성',
  data_date: '자료일',
  short_ratio_pct: '공매도 비율(%)',
  balance_qty: '잔고 수량',
  rel_change_pct: '변화율(%)',
  cover_signal: '숏커버 신호',
  surge_risk: '급증 위험',
  ratio_denominator_qty: '비율 분모 수량',
  ratio_denominator_date: '분모 기준일',
  ratio_denominator_basis: '분모 기준',
  change_basis: '변화 기준',
  sale_rows: '공매도 거래',
  loan_rows: '대차',
  sources: '원천들',
  insider_trades: '내부자 거래',
  major_holders: '주요 주주',
  treasury_events: '자사주',
  dilution_events: '희석 사건',
  repurchase_periods: '자사주 매입 기간',
  dilution_proxies: '희석 대리 지표',
  window_start: '조회 시작',
  window_end: '조회 끝',
  opinions: '의견',
  latest_date: '최근일',
  firm_count: '증권사 수',
  target_price_sample: '목표가 표본',
  target_price_avg: '목표가 평균',
  target_price_median: '목표가 중앙값',
  target_price_high: '목표가 최고',
  target_price_low: '목표가 최저',
  changed_count: '변경 수',
  row_cap_reached: '행 상한 도달',
  target_firm_count: '목표가 증권사 수',
  target_latest_date: '목표가 최근일',
  target_oldest_date: '목표가 가장 오래된 날',
  targets_stale: '목표가 낡음',
  recency_window_days: '최근성 창(일)',
  recommendations: '추천 분포',
  aggregate_opinion_score: '의견 종합 점수',
  event_date: '발표일',
  hour: '발표 시간대',
  eps_estimate: 'EPS 예상',
  revenue_estimate: '매출 예상',
  text: '원문',
  receipt_no: '접수 번호',
  accession_number: 'SEC 접수 번호',
  form_type: '서식',
  filed_at: '제출 시각',
  source_url: '원문 주소',
  atr14: 'ATR(14)',
  rsi14: 'RSI(14)',
  sma5: '이동평균 5',
  sma20: '이동평균 20',
  sma60: '이동평균 60',
  sma120: '이동평균 120',
  sma240: '이동평균 240',
  bb_lower: '볼린저 하단',
  bb_mid: '볼린저 중심',
  bb_upper: '볼린저 상단',
  high_252: '252봉 최고',
  low_252: '252봉 최저',
  prior_high: '직전 고가',
  prior_low: '직전 저가',
  supply_bucket: '매물대 구간',
  supply_zone_lo: '매물대 하단',
  supply_zone_hi: '매물대 상단',
  supply_zone_strength: '매물대 강도',
  vp_poc: '거래량 최빈 가격',
  vp_vah: '거래량 상단',
  vp_val: '거래량 하단',
  swing_support: '스윙 지지',
  swing_resistance: '스윙 저항',
  beta: '베타',
  beta_window_days: '베타 창(일)',
  beta_sample: '베타 표본',
  beta_benchmark: '베타 기준',
  realized_vol_annual_pct: '실현 변동성(연, %)',
  residual_vol_annual_pct: '잔차 변동성(연, %)',
  bar_count: '봉 수',
  section: '구획',
  revision: '리비전',
  health: '건강',
  member_revisions: '구성 리비전',
  blank_reason: '빈 칸 사유',
  // 수급·가격 탭 표 열(공매도 거래 · 대차 · 신용 · 기관 보유 행, 2026-09-27)
  date: '날짜',
  close: '종가',
  volume: '거래량',
  trade_value: '거래대금',
  short_qty: '공매도 수량',
  short_value: '공매도 금액',
  short_volume_ratio_pct: '공매도 비중(%)',
  short_value_ratio_pct: '공매도 금액 비중(%)',
  short_avg_price: '공매도 평균가',
  accum_short_qty: '누적 공매도 수량',
  accum_short_ratio_pct: '누적 공매도 비중(%)',
  loan_qty: '대차 수량',
  loan_balance_qty: '대차 잔고 수량',
  repay_qty: '상환 수량',
  balance_value: '잔고 금액',
  balance_ratio_pct: '잔고 비율(%)',
  credit_qty: '신용 수량',
  credit_balance_qty: '신용 잔고 수량',
  credit_ratio_pct: '신용 비율(%)',
  holders: '보유 기관',
  holder: '보유 기관',
  shares: '주식 수',
  holding_pct: '보유 비율(%)',
  value: '금액',
  filed_date: '신고일',
  reporter: '신고자',
  report_type: '보고 유형',
  // 2026-09-28 폰 점검 — 공매도 거래 · 주요 주주 표에 원 키로 보이던 열(실응답 키, 이름표만 — 값은 서버 원값)
  balance_change_qty: '잔고 변화 수량',
  new_qty: '신규 대차 수량',
  redeem_qty: '상환 수량(반환)',
  loan_balance_amount: '대차 잔고 금액',
  contract_pct: '계약 관련 비율(%)',
  contract_shares: '계약 관련 주식 수',
  holding_pct_change: '보유 비율 변화',
  shares_change: '주식 수 변화',
  reason: '보고 사유',
  rule: '보고 규칙',
  security_title: '증권 종류',
  cusip: 'CUSIP',
  issuer_cik: '발행사 CIK',
  previous_accession: '이전 접수 번호',
  sole_voting_power: '단독 의결권',
  shared_voting_power: '공동 의결권',
  sole_dispositive_power: '단독 처분권',
  shared_dispositive_power: '공동 처분권',
  // 2026-09-29 수급·가격 탭 원천 표(투자자별 · 신용 · 13F) — 실응답 키, 이름표만
  foreign_net_buy: '외국인 순매수',
  institution_net_buy: '기관 순매수',
  source_unit: '금액 단위',
  qty_unit: '수량 단위',
  value_unit: '금액 단위',
  amount_unit: '금액 단위',
  decomposed: '기관 세부 분해',
  foreign_net_qty: '외국인 순매수(주)',
  foreign_net_value: '외국인 순매수(금액)',
  foreign_registered_net_qty: '등록 외국인(주)',
  foreign_registered_net_value: '등록 외국인(금액)',
  foreign_unregistered_net_qty: '비등록 외국인(주)',
  foreign_unregistered_net_value: '비등록 외국인(금액)',
  institution_net_qty: '기관 순매수(주)',
  institution_net_value: '기관 순매수(금액)',
  individual_net_qty: '개인 순매수(주)',
  individual_net_value: '개인 순매수(금액)',
  bank_net_qty: '은행(주)',
  bank_net_value: '은행(금액)',
  insurance_net_qty: '보험(주)',
  insurance_net_value: '보험(금액)',
  investment_trust_net_qty: '투신(주)',
  investment_trust_net_value: '투신(금액)',
  merchant_bank_net_qty: '종금(주)',
  merchant_bank_net_value: '종금(금액)',
  other_corporation_net_qty: '기타 법인(주)',
  other_corporation_net_value: '기타 법인(금액)',
  other_financial_net_qty: '기타 금융(주)',
  other_financial_net_value: '기타 금융(금액)',
  pension_net_qty: '연기금(주)',
  pension_net_value: '연기금(금액)',
  private_fund_net_qty: '사모펀드(주)',
  private_fund_net_value: '사모펀드(금액)',
  securities_net_qty: '금융투자(주)',
  securities_net_value: '금융투자(금액)',
  settlement_date: '결제일',
  loan_balance_ratio_pct: '신용 잔고율(%)',
  loan_new_amount: '신용 신규 금액',
  loan_new_qty: '신용 신규 수량',
  loan_offer_ratio_pct: '신용 공여율(%)',
  loan_redeem_amount: '신용 상환 금액',
  loan_redeem_qty: '신용 상환 수량',
  short_loan_balance_qty: '대주 잔고 수량',
  short_loan_balance_ratio_pct: '대주 잔고율(%)',
  short_loan_new_qty: '대주 신규 수량',
  short_loan_offer_ratio_pct: '대주 공여율(%)',
  short_loan_redeem_qty: '대주 상환 수량',
  cadence: '보고 주기',
  report_period: '보고 분기',
  previous_report_period: '직전 보고 분기',
  published_through: '공개 기준',
  previous_published_through: '직전 공개 기준',
  manager_count: '보고 기관 수',
  previous_manager_count: '직전 보고 기관 수',
  reported_shares: '보고 보유 주식',
  reported_value_usd: '보고 보유 금액(USD)',
  comparable_current_shares: '비교 기관 이번 보유',
  comparable_previous_shares: '비교 기관 직전 보유',
  comparable_shares_change: '비교 기관 보유 변화',
  comparable_shares_change_pct: '비교 기관 보유 변화(%)',
  comparison_coverage_pct: '비교 대상 비중(%)',
  comparison_manager_count: '비교 기관 수',
  quality_note: '품질 메모',
  top_managers: '보유 상위 기관',
  top_increases: '보유 늘린 기관',
  top_decreases: '보유 줄인 기관',
  manager_cik: '기관 CIK',
  manager_name: '기관',
  current_shares: '이번 보유',
  previous_shares: '직전 보유',
  shares_change_pct: '보유 변화(%)',
  status: '상태',
};

/** 재무 기간 표의 열(서버 키 순서가 아니라 읽는 순서 — 값은 서버 원값). */
export const PERIOD_COLUMNS: readonly string[] = [
  'revenue',
  'operating_profit',
  'net_income',
  'gross_margin_pct',
  'revenue_yoy_pct',
  'operating_profit_yoy_pct',
  'eps',
  'roa_pct',
  'debt_ratio_pct',
  'operating_cash_flow',
];

/** 큰 금액의 자릿수 표기(원값 그대로 — 단위 환산 없음). */
export function numberText(value: unknown): string {
  if (typeof value !== 'number' || !Number.isFinite(value)) return value === null || value === undefined ? '—' : String(value);
  const abs = Math.abs(value);
  const digits = abs >= 1000 ? 0 : abs >= 1 ? 2 : 4;
  return value.toLocaleString('en-US', { maximumFractionDigits: digits });
}

/** 객체에서 키 하나(없으면 null). */
export function field(value: unknown, key: string): unknown {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) return null;
  return Object.hasOwn(value, key) ? (value as Record<string, unknown>)[key] : null;
}

// ─────────────────────────────── 종목분석 재구성(2026-09-27) ───────────────────────────────

/** 원 단위 큰 금액 — "1,197억 원" · "3.2조 원"(자릿수 표기만, 환산 없음). */
export function krwText(value: number): string {
  const abs = Math.abs(value);
  const sign = value < 0 ? '−' : '';
  if (abs >= 1e12) return `${sign}${(abs / 1e12).toLocaleString('ko-KR', { maximumFractionDigits: 1 })}조 원`;
  if (abs >= 1e8) return `${sign}${Math.round(abs / 1e8).toLocaleString('ko-KR')}억 원`;
  return `${sign}${Math.round(abs).toLocaleString('ko-KR')}원`;
}

/** 달러 큰 금액 — "$264.4B" · "$830M". */
export function usdText(value: number): string {
  const abs = Math.abs(value);
  const sign = value < 0 ? '−' : '';
  if (abs >= 1e12) return `${sign}$${(abs / 1e12).toFixed(2)}T`;
  if (abs >= 1e9) return `${sign}$${(abs / 1e9).toFixed(1)}B`;
  if (abs >= 1e6) return `${sign}$${(abs / 1e6).toFixed(0)}M`;
  return `${sign}$${abs.toLocaleString('en-US', { maximumFractionDigits: 2 })}`;
}

/** 통화 코드가 붙은 금액(재무 표) — KRW 는 억·조, USD 는 B·M, 그 밖은 자릿수. */
export function moneyText(value: number | null, currency: string | null): string {
  if (value === null || !Number.isFinite(value)) return '—';
  if (currency === 'KRW') return krwText(value);
  if (currency === 'USD') return usdText(value);
  return numberText(value);
}

/** 지표 판정 값 한 칸 — 단위(생산자 `unit`)대로: 배 · % · 점 · 금액. 없으면 —. */
export function metricValueText(value: number | null, unit: string | null): string {
  if (value === null || !Number.isFinite(value)) return '—';
  switch (unit) {
    case 'x':
      return `${value.toLocaleString('en-US', { maximumFractionDigits: 1, minimumFractionDigits: 1 })}배`;
    case 'pct':
      return `${value.toLocaleString('en-US', { maximumFractionDigits: 1, minimumFractionDigits: 1 })}%`;
    case 'score':
      return `${value}점`;
    case 'KRW':
      return krwText(value);
    case 'USD':
      return usdText(value);
    default:
      return numberText(value);
  }
}

/** 부호 붙은 백분율 "+2.69%" · "−0.04%"(서버 값 그대로 소수 둘째 자리). */
export function signedPct(value: number | null): string {
  if (value === null || !Number.isFinite(value)) return '—';
  return `${value > 0 ? '+' : value < 0 ? '−' : ''}${Math.abs(value).toFixed(2)}%`;
}

/** 10진 문자열 가격 → 자릿수 구분 글자(소수 끝 0 은 둘째 자리까지만 남긴다 — 값은 그대로). */
export function priceText(value: string | null): string {
  if (value === null) return '—';
  const [whole, frac] = value.split('.');
  const n = Number(whole);
  if (!Number.isFinite(n) || whole === '') return value;
  const trimmed = frac?.replace(/0+$/, '') ?? '';
  // 표시 자릿수(2026-10-11 대표님 승인 — 미장 229.3182 같은 넷째 자리): 1 이상은 소수 둘째 자리까지 반올림해 보이고,
  // 1 미만은 넷째 자리까지. 값(서버 10진 문자열)은 바꾸지 않는다 — 화면 글자만.
  const maxDigits = Math.abs(Number(value)) >= 1 ? 2 : 4;
  if (trimmed.length > maxDigits) {
    const shown = Math.abs(Number(value)).toLocaleString('en-US', { minimumFractionDigits: 2, maximumFractionDigits: maxDigits });
    return `${value.startsWith('-') ? '−' : ''}${shown}`;
  }
  const head = `${whole.startsWith('-') ? '−' : ''}${Math.abs(n).toLocaleString('en-US')}`;
  return trimmed ? `${head}.${trimmed.length < 2 ? trimmed.padEnd(2, '0') : trimmed}` : head;
}

const KST_SHORT = new Intl.DateTimeFormat('ko-KR', { timeZone: 'Asia/Seoul', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', hourCycle: 'h23' });

/** ISO 시각(RFC3339) → KST "MM.DD HH:MM". 해석 불가면 null. */
export function kstShort(iso: string | null): string | null {
  if (!iso) return null;
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return null;
  const p = KST_SHORT.formatToParts(d);
  const pick = (t: Intl.DateTimeFormatPartTypes) => p.find((x) => x.type === t)?.value ?? '';
  return `${pick('month')}.${pick('day')} ${pick('hour')}:${pick('minute')}`;
}

const ISO_TIME = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})$/;

/** 출처 칸으로 옮기는 메타 키(본문에서 뺀다 — 리비전 해시 · 원천 id · 관측 시각). */
export function isSourceKey(key: string): boolean {
  return (
    key === 'source_revision' ||
    key.endsWith('_revision') ||
    key.endsWith('_revisions') ||
    key === 'sources' ||
    key === 'source' ||
    key === 'observed_at' ||
    key === 'as_of' ||
    key === 'source_tr' ||
    key === 'receipt_no' ||
    key === 'accession_number' ||
    key === 'issuer_cik' ||
    key === 'cusip' ||
    key === 'previous_accession'
  );
}

/**
 * 구획 값을 읽는 모양으로 — 메타 키는 `sources` 로 빼고(출처 툴팁), null·빈 목록·빈 객체 칸은 뺀다(값이 없다는 사실은
 * 구획 사유가 말한다), ISO 시각은 KST 짧은 글자로. 값 자체는 바꾸지 않는다.
 */
export function readable(value: unknown): { value: unknown; sources: string[] } {
  const sources: string[] = [];
  const walk = (v: unknown): unknown => {
    if (typeof v === 'string' && ISO_TIME.test(v)) return kstShort(v) ?? v;
    if (Array.isArray(v)) {
      const items = v.map(walk).filter((x) => x !== undefined);
      return items.length ? items : undefined;
    }
    if (v !== null && typeof v === 'object') {
      const out: Record<string, unknown> = {};
      for (const [k, x] of Object.entries(v as Record<string, unknown>)) {
        if (isSourceKey(k)) {
          const name = ANALYSIS_KEY_LABELS[k] ?? k;
          if (typeof x === 'string' || typeof x === 'number') sources.push(`${name} ${typeof x === 'string' && ISO_TIME.test(x) ? (kstShort(x) ?? x) : x}`);
          else if (Array.isArray(x) && x.length) sources.push(`${name} ${x.join(', ')}`);
          continue;
        }
        const w = walk(x);
        if (w !== undefined) out[k] = w;
      }
      return Object.keys(out).length ? out : undefined;
    }
    if (v === null || v === undefined) return undefined;
    return v;
  };
  const cleaned = walk(value);
  return { value: cleaned ?? null, sources: [...new Set(sources)] };
}

/** 같은 날 같은 제목의 공시 묶음 — 요지(원문 AI 요약)는 묶음 안 첫 요지. 서버 순서(최신 먼저) 유지. */
export interface DisclosureGroup {
  key: string;
  date: string | null;
  title: string;
  items: EventRow[];
  digest: string | null;
  /** 날짜별 묶음을 몇 개 이었나(목록이 요지 없는 같은 제목을 접을 때). */
  runs?: number;
}

/** 공시 한 건의 원문 요지(해석 생산자의 원문 AI 요약 `interpretation.meaning.text`) — 없으면 null. */
export function digestOf(event: EventRow): string | null {
  const meaning = event.interpretation?.meaning ?? null;
  const text = meaning && typeof meaning === 'object' ? (meaning as Record<string, unknown>).text : null;
  return typeof text === 'string' && text.trim() ? text.trim() : null;
}

export function groupDisclosures(events: readonly EventRow[]): DisclosureGroup[] {
  const out: DisclosureGroup[] = [];
  const index = new Map<string, DisclosureGroup>();
  for (const e of events) {
    const day = e.date ?? e.filed_date ?? null;
    const title = e.title ?? e.classification?.form_label ?? '제목 없음';
    const key = `${day ?? '?'}|${title}`;
    let g = index.get(key);
    if (!g) {
      g = { key, date: day, title, items: [], digest: null };
      index.set(key, g);
      out.push(g);
    }
    g.items.push(e);
    g.digest ??= digestOf(e);
  }
  return out;
}
