/**
 * 요청형 시나리오(`ui.scenario_request.v1`) 가드 — 입력은 실서버 응답(2026-09-27, 워크트리 stock-surface 가 lake·러너 DB 를 읽어 낸
 * 값, 시험 하네스 경로만 정리)이다. 가드는 null 을 0·빈 목록으로 바꾸지 않고, 성립 여부는 서버 값 그대로 남긴다.
 * (구 스캔 행 근거 모델 `ui.candidate_detail.v1` 은 ③ 2026-10-14 에 서버와 함께 없앴다 — 그 시험도 함께 지웠다.)
 */
import { describe, expect, it } from 'vitest';
import built from './__fixtures__/scenario_request_built.json';
import none from './__fixtures__/scenario_request_none.json';
import nobars from './__fixtures__/scenario_request_nobars.json';
import { detailPath, parseDetail, parseScenarioRequestEnvelope } from './scenarioRequest';

const clone = <T>(v: T): T => structuredClone(v);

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

  it('요청 종류는 시나리오 · 셋업 검색 둘 — 시나리오 종류는 시나리오 가드로 읽는다', () => {
    expect(parseDetail('scenario', clone(built)).schema).toBe('ui.scenario_request.v1');
  });

  it('주소 — 시장·종목만, 순서 고정', () => {
    expect(detailPath({ kind: 'scenario', market: 'KR', symbol: '005930' })).toBe('/api/v1/scenario?market=KR&instrument=005930');
    expect(detailPath({ kind: 'scenario', market: 'US', symbol: 'NVDA' })).toBe('/api/v1/scenario?market=US&instrument=NVDA');
  });
});
