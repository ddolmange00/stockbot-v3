/**
 * 자동매매 · 포트폴리오 · 복기·검증(plan/UI.md §5.2 P1–P6 · R1–R4, 원천 §18)의 표시 계산 — 배치와 글자만 만든다.
 * 값·판정은 만들지 않는다: 비중(bp)·합계·대조 결과·순서는 서버 값 그대로, 없는 값은 서버가 칸(`zone`)까지 정해 보낸 계약 공백 줄.
 * 여기서 하는 일은 셋뿐이다 — 공백 코드의 화면 이름, bp 정수의 % 표기, 서버가 정렬해 보낸 목록의 앞·뒤 자르기.
 */
import type { Verdict } from '../../data/attribution';
import type { SessionRow, ZonedGap } from '../../data/runtime';

/**
 * 복기 피드백 머리글 — 서버 판정 상태(FIRED · NOT_FIRED · INSUFFICIENT_SAMPLE)를 센 것 그대로(검수 G-11: 해당이 없을 때
 * '표본 게이트 미달'로 단정하지 않는다). 판정이 하나도 없으면 null.
 */
export function feedbackMeta(verdicts: readonly Pick<Verdict, 'status'>[]): { tone: 'warn' | 'muted'; text: string } | null {
  if (!verdicts.length) return null;
  const n = (s: Verdict['status']) => verdicts.filter((v) => v.status === s).length;
  const [fired, quiet, thin] = [n('FIRED'), n('NOT_FIRED'), n('INSUFFICIENT_SAMPLE')];
  const text = [fired ? `해당 ${fired}` : null, quiet ? `미해당 ${quiet}` : null, thin ? `표본 미달 ${thin}` : null].filter(Boolean).join(' · ');
  return { tone: fired ? 'warn' : 'muted', text };
}

/** §18 계약 공백 코드 → 화면 이름(§7 이동 항목의 새 자리 이름과 같게). 모르는 코드는 원문 그대로. */
export const GAP_LABEL: Readonly<Record<string, string>> = {
  valuation: '평가액 · 수익률 · 노출 %',
  combined: '국장·미장 합산',
  equity_curve: '평가 NAV 곡선 · MDD',
  benchmark_race: '벤치마크 레이스(브리핑에서 이동)',
  sleeve_targets: '목표 비중(공격·코어·현금)',
  sector_allocation: '섹터 배분',
  top_up_allocation: '충전 배분',
  unrealized_pnl: '보유 손익',
  thesis_state: '논지 상태',
  sleeve_discipline: '슬리브 규율(지평·손절폭·손익비)',
  placement_rationale: '세부 배치 근거',
  build_plan_status: '구축 계획 상태(VALID)',
  market_scope: '시장 범위',
  transition_triggers: '전이 트리거',
  pre_event_positioning: '지표 선행 포지셔닝(D-1)',
  tax_split: '세금 분리',
  eod_review: 'EOD 복기 · 자기 비판 · 요청',
  weekly_review: '주간 복기(손실 4분류 · 규칙 준수율 · 조치)',
  r_multiple: '청산 R 배수',
  sleeve_performance: '슬리브·전략 성과(승률 · 평균 R · PF · MDD)',
  no_trade_outcome_labels: '미진입 사후 결과 라벨',
  candidate_grade_forward: '후보 등급 사후 적중(국장·미장)',
  direction_grade: '방향 등급',
  tag_edge: '태그 edge(FDR) · 태그 lift 상위 8',
  event_window_cohort: '이벤트 창 코호트',
  setup_tables: '셋업·등급·상황·레짐×방향·LLM arm 표',
  llm_comparison: 'LLM 비교군(미장 LLM 증분가치)',
  deterministic_baseline: '비교군 — 결정론 기준선',
  adoption_hit_series: '채택 적중률 시계열',
  external_signal_scorecard: '외부 컨텍스트 신호 적중 점수판(브리핑에서 이동)',
  holding_narrative_coverage: '보유 서술 커버리지(품질)',
  fill_calibration: '체결 모델 보정(Brier · 신뢰도 구간 · 무체결률)',
  shadow_divergence: 'Python↔Rust 결정 차이 원장',
  improvement: '개선 실행(유의 태그 · 승격/미승격 · 이력)',
  strategy_proposals: '대기 전략 제안',
  live_session_audit: 'legacy 세션 감사',
  // §18.1 복기 귀인
  detector_record: '후보의 검출기 기록',
  intraday_path: '보유 중 분봉 경로',
  accumulate_returns: '적립 자본 수익 지표',
  no_trade_fees: '미진입 사후 결과 비용 반영',
  // §16 계좌 장부 · 모의투자 탭(2026-10-04)
  broker_account: '브로커 실계좌',
  growth_curve: '입금 보정 NAV 곡선',
  plan_compliance: '보유 계획 준수',
  broker_cash: '브로커 주문가능현금',
  broker_cash_as_of: '브로커 현금 기준 시각',
  broker_order_id: '브로커 주문번호(ODNO)',
  unknown_orders: '브로커에만 있는 주문',
  reconcile_divergence: '러너 장부·브로커 불일치',
  // 모의투자 탭 2단계(ui.runtime_paper.v1)
  broker_total_eval: '브로커 총평가금액',
  broker_holdings: '브로커 잔고의 종목별 보유',
  // 러너 모의 계좌(ui.runtime_paper_accounts.v1)
  account_as_of: '러너 모의 계좌 상태의 계좌별 시각',
};

export function gapLabel(field: string): string {
  return GAP_LABEL[field] ?? field;
}

/** 서버가 그 칸에 둔 공백 줄(순서 그대로). */
export function gapsIn(gaps: readonly ZonedGap[], zone: string): ZonedGap[] {
  return gaps.filter((g) => g.zone === zone);
}

/** 서버 bp 정수 → "12.34%"(표기만 — 비율을 다시 계산하지 않는다). null = "—". */
export function shareText(bp: number | null): string {
  if (bp === null) return '—';
  const whole = Math.trunc(bp / 100);
  const frac = Math.abs(bp % 100)
    .toString()
    .padStart(2, '0');
  return `${bp < 0 && whole === 0 ? '−' : ''}${whole}.${frac}%`;
}

/**
 * 서버가 실현 손익 큰 순으로 보낸 목록의 앞 n · 뒤 n(겹치지 않게). 행이 2n 보다 적으면 뒤쪽은 앞쪽에 없는 나머지만.
 * 순서·선정 기준은 서버 정렬이다(여기서 다시 정렬하지 않는다).
 */
export function ends<T>(rows: readonly T[], n: number): { top: T[]; bottom: T[] } {
  const top = rows.slice(0, n);
  const rest = rows.slice(top.length);
  const bottom = rest.slice(Math.max(0, rest.length - n)).reverse();
  return { top, bottom };
}

/** 봉인 세션의 원가 기준 장부 — 스파크라인 점(오래된 것부터). 봉인 전 세션은 장부가 없어 뺀다(0 으로 두지 않는다). */
export function sealedSeries(rows: readonly SessionRow[]): (readonly [string, number])[] {
  return rows
    .filter((r): r is SessionRow & { sealed_at: string; books: NonNullable<SessionRow['books']> } => r.sealed_at !== null && r.books !== null)
    .map((r) => [r.sealed_at, Number(r.books.book_at_cost)] as const)
    .reverse();
}
