/**
 * §17.1 정보 카드 모델 가드 — 입력은 실서버 응답(2026-09-27, 워크트리 stock-surface 가 실제 스캔 파일·lake·러너 DB 를 읽어 낸 값,
 * 시험 하네스 경로만 정리)이다. 가드는 null 을 0·빈 목록으로 바꾸지 않고, 강조 레벨·성립 여부는 서버 값 그대로 남긴다.
 */
import { describe, expect, it } from 'vitest';
import kr from './__fixtures__/candidate_detail_kr.json';
import us from './__fixtures__/candidate_detail_us.json';
import built from './__fixtures__/scenario_request_built.json';
import none from './__fixtures__/scenario_request_none.json';
import nobars from './__fixtures__/scenario_request_nobars.json';
import { ContractError } from './contracts';
import { detailPath, parseCandidateDetailEnvelope, parseScenarioRequestEnvelope } from './candidateDetail';

const clone = <T>(v: T): T => structuredClone(v);

describe('ui.candidate_detail.v1', () => {
  it('돌파 대기 행은 스캔 전략 자신의 저항을 강조한다(평평한 지지 5,750 이 아니라) — 서버 값 그대로', () => {
    const d = parseCandidateDetailEnvelope(clone(kr)).data;
    expect(d.found).toBe(true);
    expect(d.why?.entry_strategy).toBe('BREAKOUT_WAIT');
    expect(d.levels?.emphasis.role).toBe('RESISTANCE');
    expect(d.levels?.emphasis.price).toBe(11180);
    expect(d.levels?.emphasis.basis).toBe('PLAYBOOK_LEVELS');
    expect(d.levels?.key?.support).toBe(5750);
    // 스캔 때 정합: 돌파는 거부(오래됨), 눌림 매수는 정합(진입·손절 있음).
    const outcomes = d.scenario_match!.outcomes;
    expect(outcomes.map((o) => o.status)).toEqual(['REJECTED', 'SUPPORTED']);
    expect(outcomes[1].entry).toBe(14030);
    expect(outcomes[1].stop).toBe(12690);
    // 발화 신호와 검색식 탈락은 생산자 접미 문법으로 나뉘어 온다.
    expect(d.why!.signals.detected).toContain('POCKET_PIVOT_DETECTED');
    expect(d.why!.signals.screener_misses.length).toBeGreaterThan(0);
    expect(d.why!.playbook_score?.axes.find((a) => a.axis === 'level_strength')?.score).toBeNull();
  });

  it('미장 행 — 진입 대기 라벨·정합이 없으면 강조 레벨 없음 + 사유, 공백은 gaps', () => {
    const d = parseCandidateDetailEnvelope(clone(us)).data;
    expect(d.found).toBe(true);
    expect(d.levels?.emphasis.role).toBeNull();
    expect(d.levels?.emphasis.blank_reason).toBeTruthy();
    expect(d.scenario_match).toBeNull();
    expect(d.gaps.map((g) => g.field)).toEqual(expect.arrayContaining(['scenario_match', 'entry_strategy']));
    expect(d.why!.signals.engines.length).toBeGreaterThan(0);
  });

  it('강조 역할이 어휘 밖이면 계약 오류', () => {
    const bad = clone(kr) as Record<string, any>;
    bad.data.levels.emphasis.role = 'MIDDLE';
    expect(() => parseCandidateDetailEnvelope(bad)).toThrow(ContractError);
  });
});

describe('ui.scenario_request.v1', () => {
  it('성립 — 트리거·손절·유효기간·1R 은 서버 값, 분석용 표지가 늘 붙는다', () => {
    const s = parseScenarioRequestEnvelope(clone(built)).data;
    expect(s.status).toBe('SCENARIO');
    expect(s.read_only).toMatchObject({ analysis_only: true, bot_candidate: false, orders: false, reservations: false, runner_state_changed: false });
    expect(s.scenario?.entry).toBe('9180');
    expect(s.scenario?.stop).toBe('8890');
    expect(s.scenario?.target).toBeNull();
    expect(s.scenario?.target_rule).toBe('TRAIL');
    expect(s.scenario?.expiry_at).toBe('2026-10-01T06:30:00.000000Z');
    expect(s.gates.every((g) => g.passed === true)).toBe(true);
    expect(s.package?.strategy_id).toBe('S04_SWING_BREAKOUT');
  });

  it('불성립 — 왜 안 되는지(검출 없음)와 검출기별 미달 조건', () => {
    const s = parseScenarioRequestEnvelope(clone(none)).data;
    expect(s.status).toBe('NO_SCENARIO');
    expect(s.verdict.code).toBe('NO_LIVE_DETECTION');
    expect(s.scenario).toBeNull();
    const momentum = s.detectors.find((d) => d.detector === 'MOMENTUM_52W')!;
    expect(momentum.evaluated).toBe(true);
    expect(momentum.fired).toBe(false);
    expect(momentum.reasons.length).toBeGreaterThan(0);
  });

  it('일봉이 없으면 NOT_READY + 사유(빈 시나리오로 보이지 않음)', () => {
    const s = parseScenarioRequestEnvelope(clone(nobars)).data;
    expect(s.status).toBe('NOT_READY');
    expect(s.verdict.code).toBe('NO_BARS');
    expect(s.runner.tracked).toBe(false);
  });

  it('주소 — 시장·종목만, 순서 고정', () => {
    expect(detailPath({ kind: 'scenario', market: 'KR', symbol: '005930' })).toBe('/api/v1/scenario?market=KR&instrument=005930');
    expect(detailPath({ kind: 'candidate', market: 'US', symbol: 'NVDA' })).toBe('/api/v1/discover/candidate?market=US&symbol=NVDA');
  });
});
