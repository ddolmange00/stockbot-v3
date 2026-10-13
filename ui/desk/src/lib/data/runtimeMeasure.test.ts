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
    // 구간 축(섹터 열기 · 52주 위치 · 존 hold)도 같은 lot — 표지 전 lot 은 구간을 짓지 않는다.
    for (const axis of ['sector_heat', 'high52w', 'zone_hold'] as const) {
      expect(d.r_stats?.axes[axis].map((r) => r.key)).toEqual(['AXIS_NOT_STAMPED']);
    }
    expect(d.recalibration?.status).toBe('LOCKED');
    expect(d.recalibration?.min_n).toBe(100);
    expect(d.recalibration?.step_caps.map((c) => c.confidence)).toEqual(['STRONG', 'MEDIUM', 'WEAK']);
    expect(d.capacity?.rows).toEqual([]);
    expect(d.capacity?.lake_blank_reason).toBeTruthy();
    // 생산자 세션이 없는 세계 — 집계 칸은 null, 사유 하나(0 % 로 그리지 않는다).
    expect(d.capture?.cumulative).toBeNull();
    expect(d.capture?.weekly).toBeNull();
    expect(d.capture?.blank_reason).toBe('최근 26주에 놓친 급등주 일일 생산자(stock-analysis capture) 결과가 없음');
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

  it('급등주 포착 — 서버 집계를 그대로(포착 = 진입·보유, 분모 = 러너가 돈 세션), 단계·원인은 생산자 코드', () => {
    const counts = {
      sessions: 1, movers: 5, seen: 4, not_seen: 1,
      candidate_or_better: 3, candidate_pct: 75, candidate_pct_blank_reason: null,
      watch_or_better: 3, watch_pct: 75, watch_pct_blank_reason: null,
      caught: 2, caught_pct: 50, caught_pct_blank_reason: null,
      top_causes: [{ cause_source: 'NO_TRADE', cause_code: 'SAFETY_DENY', n: 1 }],
    };
    const d = measure('KR', (r) => {
      r.data.capture = {
        weekly: [{ ...counts, week: '2025-W42' }],
        cumulative: counts,
        latest: {
          session: '2025-10-14',
          rows_total_count: 1,
          rows: [{
            instrument_id: '000001', runner_instrument: 'KRX:000001', change_pct: 29.9, stage: 'HELD', runner_seen: true,
            cause_source: null, cause_source_blank_reason: { code: 'NOT_APPLICABLE', text: '포착됨(진입·보유) — 놓친 원인 없음' },
            cause_code: null, cause_code_blank_reason: { code: 'NOT_APPLICABLE', text: '포착됨(진입·보유) — 놓친 원인 없음' },
            cause_detail: null, cause_detail_blank_reason: { code: 'NOT_APPLICABLE', text: '포착됨(진입·보유) — 놓친 원인 없음' },
            nearest_setup: null, nearest_setup_blank_reason: { code: 'NOT_APPLICABLE', text: '셋업 판정 원인이 아님' },
            nearest_distance_atr: null, nearest_distance_atr_blank_reason: { code: 'NOT_APPLICABLE', text: '셋업 판정 원인이 아님' },
            first_rank_list: 'FLUCT',
          }],
        },
        threshold_pct: 15,
        rule: 'mover-capture.2026-10-14.1',
        basis: 'b',
        blank_reason: null,
      };
    });
    expect(d.capture?.cumulative?.caught_pct).toBe(50);
    expect(d.capture?.weekly?.[0].week).toBe('2025-W42');
    const m = d.capture?.latest?.rows[0];
    expect(m?.stage).toBe('HELD');
    expect(m?.cause_code).toBeNull();
    expect(m?.reasons.cause_code).toBe('포착됨(진입·보유) — 놓친 원인 없음');
    // 생산자 단계 어휘 밖은 거부.
    expect(() =>
      measure('KR', (r) => {
        r.data.capture = { ...structuredClone(r.data.capture), weekly: null, cumulative: counts, latest: { session: '2025-10-14', rows_total_count: 1, rows: [{ ...structuredClone(m), stage: 'CAUGHT' }] }, threshold_pct: 15, rule: 'x', basis: 'b', blank_reason: null };
      }),
    ).toThrow(ContractError);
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
