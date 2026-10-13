/**
 * TRADING-PIPELINE §16 목표 측정 — `ui.runtime_measure.v1` 가드. 입력은 Rust 생산자 골든(`surface_review.rs`
 * golden_measure_for_both_markets — 복기 골든과 같은 러너 세계를 요청 때 읽은 값): 국장 = 닫힌 lot 1(1R 없음)·마감 점 한 주,
 * 미장 = 빈 장부. 사유는 응답 입구에서 문장이 되고(SB-52), 값이 없으면 null 그대로 — 0 으로 바꾸지 않는다.
 */
import { describe, expect, it } from 'vitest';
import { ContractError } from './contracts';
import { parseRuntimeDetail, runtimePath } from './runtime';
import type { RuntimeMeasureData } from './runtimeMeasure';
import { fixtureRuntime } from '../fixtures/index';

type Loose = Record<string, any>;

function raw(market: 'KR' | 'US'): Loose {
  return structuredClone(fixtureRuntime('a', { kind: 'measure', market })) as Loose;
}

function measure(market: 'KR' | 'US', edit?: (r: Loose) => void): RuntimeMeasureData {
  const r = raw(market);
  edit?.(r);
  const env = parseRuntimeDetail('measure', r);
  if (env.schema !== 'ui.runtime_measure.v1') throw new Error(env.schema);
  return env.data;
}

describe('§16 목표 측정 — 생산자 골든은 가드를 통과한다(두 시장)', () => {
  it('요청 주소는 시장 하나', () => {
    expect(runtimePath({ kind: 'measure', market: 'KR' })).toBe('/api/v1/runtime/measure?market=KR');
  });

  it('국장 — 주간(앞 주 없음), 큰 수익 몫(lot 1 = 100 %), R(1R 없는 lot 은 세되 평균하지 않음), 재보정 잠금', () => {
    const d = measure('KR');
    expect(d.market).toBe('KR');
    expect(d.currency).toBe('KRW');
    expect(d.weekly?.target_band_pct).toEqual([10, 30]);
    const w = d.weekly?.rows[0];
    expect(w?.week).toBe('2023-W46');
    expect(w?.return_pct).toBeNull();
    expect(w?.band).toBeNull();
    expect(w?.blank_reason).toContain('앞 주에 세션 마감 점이 없음');
    expect(d.winners?.cumulative).toEqual({ top1_share_pct: 100, top3_share_pct: 100, n_lots: 1, blank_reason: null });
    expect(d.r_stats?.all.n).toBe(0);
    expect(d.r_stats?.all.n_without_r).toBe(1);
    expect(d.r_stats?.all.mean_r).toBeNull();
    expect(d.r_stats?.all.mean_r_blank_reason).toBeTruthy();
    expect(d.r_stats?.axes.playbook.map((r) => r.key)).toEqual(['AXIS_NOT_STAMPED']);
    expect(d.recalibration?.status).toBe('LOCKED');
    expect(d.recalibration?.min_n).toBe(100);
    expect(d.recalibration?.step_caps.map((c) => c.confidence)).toEqual(['STRONG', 'MEDIUM', 'WEAK']);
    expect(d.capacity?.rows).toEqual([]);
    expect(d.capacity?.lake_blank_reason).toBeTruthy();
    expect(d.capture).toEqual({ rows: null, blank_reason: '놓친 급등주 일일 생산자(stock-analysis capture) 결과가 아직 없음' });
    expect(d.limits.map((l) => l.code)).toEqual(['WATCH_IS_ENTRY_STATE', 'NAV_SESSION_CLOSE_ONLY']);
    expect(d.blank_reason).toBeNull();
  });

  it('미장 — 같은 모델, 빈 장부는 0 행 + 사유(구획이 null 이 아니다)', () => {
    const d = measure('US');
    expect(d.currency).toBe('USD');
    expect(d.weekly?.rows).toEqual([]);
    expect(d.weekly?.blank_reason).toContain('세션 마감 NAV 점 없음');
    expect(d.winners?.cumulative.top1_share_pct).toBeNull();
    expect(d.winners?.cumulative.blank_reason).toBe('이 기간에 닫힌 lot 없음');
    expect(d.r_stats?.all.n).toBe(0);
    expect(d.r_stats?.all.win_rate_pct_blank_reason).toBeTruthy();
    expect(Object.values(d.r_stats?.axes ?? {}).every((rows) => rows.length === 0)).toBe(true);
    expect(d.recalibration?.cells).toEqual([]);
  });

  it('서버가 판정한 주간 수익과 밴드는 그대로(음수 수익도 숫자)', () => {
    const d = measure('KR', (r) => {
      Object.assign(r.data.weekly.rows[0], { from_date: '2023-11-10', return_pct: -4.25, band: 'BELOW', blank_reason: null });
    });
    expect(d.weekly?.rows[0]).toMatchObject({ from_date: '2023-11-10', return_pct: -4.25, band: 'BELOW', blank_reason: null });
  });

  it('계약 밖 값은 거부 — 문자열 숫자 · 어휘 밖 밴드 · 음수 건수 · 재보정이 잠금이 아님', () => {
    const bad: ((r: Loose) => void)[] = [
      (r) => (r.data.weekly.rows[0].return_pct = '12.0'),
      (r) => (r.data.weekly.rows[0].band = 'GREAT'),
      (r) => (r.data.winners.cumulative.n_lots = -1),
      (r) => (r.data.recalibration.status = 'OPEN'),
      (r) => delete r.data.weekly.rows[0].to_date,
    ];
    for (const edit of bad) expect(() => measure('KR', edit)).toThrow(ContractError);
  });

  it('구획이 통째로 null 이면(계좌 없음) 맨 위 사유가 이유', () => {
    const d = measure('US', (r) => {
      Object.assign(r.data, {
        account_id: null,
        currency: null,
        weekly: null,
        winners: null,
        r_stats: null,
        recalibration: null,
        capacity: null,
        capture: null,
        blank_reason: '이 시장의 Shadow 계좌 행 없음',
      });
    });
    expect(d.weekly).toBeNull();
    expect(d.blank_reason).toBe('이 시장의 Shadow 계좌 행 없음');
  });
});
