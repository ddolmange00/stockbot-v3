/**
 * §3-2a 선정 품질 축(STRATEGY §3-2a · PLAN STR-30) — 재무 탭 `body.selection_quality` 가드. 생산자(stock-analysis
 * screen-inputs, features 세트 `scrin_select`)의 최신 실행을 서버가 그대로 옮긴 사실이다: 규칙 판정·백분위·모집단 탈락
 * 조건·MISSING 사유는 서버가 낸 값이고, 화면은 점수·순위·판정을 만들지 않는다. 가중 0 관측(러너 후보 태그 → tag edge 측정)이라
 * 선정·진입·사이징에 쓰이지 않는다.
 */
import { boolOrNull, dateOrNull, has, list, num, numOrNull, obj, oneOf, oneOfOrNull, opt, str, strOrNull, timeOrNull } from './guard';

export const SELECT_RULE_IDS = ['rule_a_trend_cash', 'rule_b_high_value'] as const;
export const SELECT_FACTORS = ['near_high', 'trend_tpl', 'cash_quality', 'earn_yield', 'adv20_research'] as const;

export interface SelectionRule {
  id: (typeof SELECT_RULE_IDS)[number];
  /** 러너 후보 태그 이름(tag edge 표와 같은 이름). */
  tag: string;
  /** 1 = true · 0 = false · MISSING = null(사유 = missingReason). */
  verdict: boolean | null;
  /** 생산자 사유 행의 이름(SELECT_MISSING_REASONS) · unrecorded = 이전 판본이라 사유 행 없음 · unlisted_reason_code · not_produced. */
  missingReason: string | null;
  /** 생산자 사유 코드 원값(1~4, 표에 없는 코드 포함) — 사유 행이 없으면 null. */
  missingReasonCode: number | null;
  /** 규칙 점수 내림차순 백분위(낮을수록 좋음, 상위 10% = 0.10 이하). */
  pctile: number | null;
}

export type SelectionQuality =
  | { kind: 'blank'; blankReason: string }
  | {
      kind: 'facts';
      /** 판단 권한 — 계약상 늘 `OBSERVATION_WEIGHT_0`(검증된 값). 화면의 관측 표지가 읽는다. */
      authority: 'OBSERVATION_WEIGHT_0';
      featureVersion: string;
      /** 판정한 D1 세션(YYYY-MM-DD). */
      session: string | null;
      cutoffAt: string | null;
      producedAt: string | null;
      /** 러너가 읽을 수 있게 되는 시각(적재 + 판독 지연) — 옛 서버면 null. */
      knowableAt: string | null;
      /** 지금 알 수 있는 마지막 완료 일봉의 날짜(러너가 판정을 맞춰 보는 세션) — 옛 서버·종합 경로 밖이면 null. */
      asOfSession: string | null;
      /** 판정 세션 ≠ asOfSession — 러너는 이 판정을 '모름'으로 읽는다. 모르면 null. */
      stale: boolean | null;
      asOfSessionBlankReason: string | null;
      eligible: boolean | null;
      ineligibleBits: number | null;
      /** 모집단 탈락 조건 코드(서버가 ineligible_bits 를 나눈 것). */
      ineligible: string[] | null;
      rules: SelectionRule[];
      factors: Record<(typeof SELECT_FACTORS)[number], number | null>;
      fundFiscalYear: number | null;
      fundScope: 'consolidated' | 'separate' | null;
    };

/** 없거나 null = 이 서버 판본이 블록을 내지 않음(null). */
export function parseSelectionQuality(value: unknown, path: string): SelectionQuality | null {
  if (value === undefined || value === null) return null;
  const o = obj(value, path);
  const blankReason = strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`);
  if (blankReason !== null) return { kind: 'blank', blankReason };
  const authority = oneOf(has(o, 'authority', path), `${path}.authority`, ['OBSERVATION_WEIGHT_0'] as const);
  const f = obj(has(o, 'factors', path), `${path}.factors`);
  const ineligible = has(o, 'ineligible', path);
  return {
    kind: 'facts',
    authority,
    featureVersion: str(has(o, 'feature_version', path), `${path}.feature_version`),
    session: dateOrNull(has(o, 'session', path), `${path}.session`),
    cutoffAt: timeOrNull(has(o, 'cutoff_at', path), `${path}.cutoff_at`),
    producedAt: timeOrNull(has(o, 'produced_at', path), `${path}.produced_at`),
    knowableAt: timeOrNull(opt(o, 'knowable_at'), `${path}.knowable_at`),
    asOfSession: dateOrNull(opt(o, 'as_of_session'), `${path}.as_of_session`),
    stale: boolOrNull(opt(o, 'stale'), `${path}.stale`),
    asOfSessionBlankReason: strOrNull(opt(o, 'as_of_session_blank_reason'), `${path}.as_of_session_blank_reason`),
    eligible: boolOrNull(has(o, 'eligible', path), `${path}.eligible`),
    ineligibleBits: numOrNull(has(o, 'ineligible_bits', path), `${path}.ineligible_bits`),
    ineligible: ineligible === null ? null : list(ineligible, `${path}.ineligible`, str),
    rules: list(has(o, 'rules', path), `${path}.rules`, (v, rp) => {
      const r = obj(v, rp);
      return {
        id: oneOf(has(r, 'id', rp), `${rp}.id`, SELECT_RULE_IDS),
        tag: str(has(r, 'tag', rp), `${rp}.tag`),
        verdict: boolOrNull(has(r, 'verdict', rp), `${rp}.verdict`),
        missingReason: strOrNull(has(r, 'missing_reason', rp), `${rp}.missing_reason`),
        missingReasonCode: numOrNull(opt(r, 'missing_reason_code'), `${rp}.missing_reason_code`),
        pctile: numOrNull(has(r, 'pctile', rp), `${rp}.pctile`),
      };
    }),
    factors: Object.fromEntries(SELECT_FACTORS.map((k) => [k, numOrNull(has(f, k, `${path}.factors`), `${path}.factors.${k}`)])) as Record<
      (typeof SELECT_FACTORS)[number],
      number | null
    >,
    fundFiscalYear: (() => {
      const y = has(o, 'fund_fiscal_year', path);
      return y === null ? null : num(y, `${path}.fund_fiscal_year`);
    })(),
    fundScope: oneOfOrNull(has(o, 'fund_scope', path), `${path}.fund_scope`, ['consolidated', 'separate'] as const),
  };
}
