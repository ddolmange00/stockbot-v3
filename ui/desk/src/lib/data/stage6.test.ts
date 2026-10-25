/**
 * §20 단계 6 가드 · 화면 표기. 입력은 Rust 생산자 골든(rust/stock-host/tests/fixtures/stage6/golden — 합성 원천을 표면 모듈로 읽은 값)이다.
 */
import { describe, expect, it } from 'vitest';
import { fixtureTopic } from '../fixtures/index';
import { fillsOf, fracPct, holdingsOf, roundDecimal, signedAmount, amountText } from '../pages/account/view';
import { ContractError } from './contracts';
import { STAGE6_TOPICS, topicForWs } from './protocol';
import { packageReadinessOf, parseAccount, parseDataHealth, parseLogTail } from './stage6';

// eslint 없는 테스트 전용 느슨한 모양 — 골든 복사본을 고쳐 가드가 거부하는지 본다.
type Loose = Record<string, any>;

const raw = (id: (typeof STAGE6_TOPICS)[number]): Loose => structuredClone(fixtureTopic('a', id)) as Loose;

function contractPath(fn: () => unknown): string {
  try {
    fn();
  } catch (e) {
    if (e instanceof ContractError) return e.path;
    throw e;
  }
  throw new Error('ContractError 가 나지 않음');
}

describe('계좌(ui.account.v1) — 생산자 골든', () => {
  it('두 시장은 따로 — 그 시장 통화의 예수금·NAV·실현만', () => {
    const d = parseAccount(raw('account')).data;
    expect(d.broker.status).toBe('LIVE');
    expect(d.broker.account_ref).toBe('toss_acct_…aabb');
    expect(d.markets.KR.currency).toBe('KRW');
    expect(d.markets.US.currency).toBe('USD');
    expect(d.markets.KR.totals?.nav).toBe('2173500');
    expect(d.markets.US.totals?.nav).toBe('1112.95');
    expect(d.markets.KR.realized.periods?.today.amount).toBe('64395');
    expect(d.markets.US.realized.periods?.today.amount).toBe('38.906666666667');
    expect(d.combined.basis).toBe('DISPLAY_ONLY');
    expect(d.curve.flow_adjusted).toBeNull();
    expect(d.defects).toEqual([]);
    expect(d.row_defects).toHaveLength(1);
  });

  it('주제·WS 이름이 서버 invalidate topic 과 맞는다', () => {
    expect(topicForWs('account')).toBe('account');
    expect(topicForWs('data_health')).toBe('systemData');
    expect(topicForWs('system_logs')).toBe('systemLogs');
  });

  it('보유 행 하나의 결함은 그 행만 뺀다 · 모르는 상태 어휘는 모델 오류', () => {
    const r = raw('account');
    r.data.markets.KR.holdings[0].quantity = 'five';
    const d = parseAccount(r).data;
    expect(d.markets.KR.holdings).toHaveLength(1);
    expect(d.defects[0].list).toBe('$.data.markets.KR.holdings');

    const bad = raw('account');
    bad.data.broker.status = 'FRESH';
    expect(contractPath(() => parseAccount(bad))).toBe('$.data.broker.status');

    // 입금 보정 곡선은 생산자가 없다 — 값이 오면(화면이 만든 것처럼) 거부.
    const faked = raw('account');
    faked.data.curve.flow_adjusted = [];
    expect(contractPath(() => parseAccount(faked))).toBe('$.data.curve.flow_adjusted');
  });

  it('스냅샷이 없으면 보유는 null(빈 목록이 아니다)', () => {
    const r = raw('account');
    r.data.markets.US.holdings = null;
    r.data.markets.US.holdings_blank_reason = '토스 계좌 스냅샷이 아직 발행되지 않음';
    const d = parseAccount(r).data;
    expect(holdingsOf(d, 'US')).toBeNull();
    // 국장 2 + 시장 밖 1.
    expect(holdingsOf(d, 'ALL')?.length).toBe(3);
  });

  it('체결 기간 창은 서버가 준 그 시장 현지 날짜로 자른다', () => {
    const d = parseAccount(raw('account')).data;
    expect(fillsOf(d, 'US', 'today').map((f) => f.order_id)).toEqual(['u3']);
    // u2 는 KST 로 09-25 지만 뉴욕 날짜 09-24 — 미장 '오늘'이 아니다.
    expect(fillsOf(d, 'US', 'week').map((f) => f.order_id)).toEqual(['u3', 'u2', 'u1']);
    expect(fillsOf(d, 'KR', 'today').map((f) => f.order_id)).toEqual(['o3']);
    expect(fillsOf(d, 'ALL', 'all')).toHaveLength(d.fills.length);
  });
});

describe('시스템(ui.data_health.v1 · ui.log_tail.v1) — 생산자 골든', () => {
  it('lake·적재·수집기·권한·구획·완결성', () => {
    const d = parseDataHealth(raw('systemData')).data;
    expect(d.lake.markets.KR.status).toBe('OK');
    expect(d.lake.markets.KR.committed_at).toBeNull(); // 골든의 벽시계 자리표시 → null
    expect(d.lake.markets.US.status).toBe('MISSING');
    expect(d.ingest.markets.KR.unfinished).toBe(true);
    expect(d.collector.rows[0].collector_state).toBe('IDLE');
    expect(d.authority.fence).toBe('PYTHON_LEGACY');
    // 퇴역한 구획(candidates · intake_funnel · 구 Python 생산자 9구획)은 목록에서 빠짐(3fb828cc0 리드 10-18 · FIX-1021 B6).
    expect(d.sections.rows?.map((r) => r.health)).toEqual(['LIVE']);
    expect(d.completeness.markets.KR.report?.axes).toHaveLength(2);
  });

  it('패키지 준비도 — summary 그대로, 측정 안 함은 0 이 아니라 사유, 형식이 틀린 값은 null', () => {
    expect(packageReadinessOf(null)).toBeNull();
    expect(packageReadinessOf({ ok: 1 })).toBeNull();
    const nm = packageReadinessOf({ package_readiness: { status: 'not_measured', reason: '옵트인 — 탐침 꺼짐', session: '2026-10-07', probe_at: null, packages: {} } });
    expect(nm).toEqual({ status: 'not_measured', reason: '옵트인 — 탐침 꺼짐', session: '2026-10-07', probe_at: null, packages: [] });
    const ok = packageReadinessOf({
      package_readiness: {
        status: 'ok', reason: null, session: '2026-10-07', probe_at: '2026-10-07T23:55:00+00:00',
        packages: { 'S04@1.4.0': { total: 900, entry_eligible: 0, blocked: 40, awaiting_live_tape: 800, lake_ready: 800, unknown: 60, not_ready_required: ['SESSION.ACTIVITY'], degraded_optional: [] } },
      },
    });
    expect(ok?.packages[0]).toEqual(['S04@1.4.0', { total: 900, entry_eligible: 0, blocked: 40, awaiting_live_tape: 800, lake_ready: 800, unknown: 60, not_ready_required: ['SESSION.ACTIVITY'], degraded_optional: [] }]);
    const bad = packageReadinessOf({ package_readiness: { status: 'ok', packages: { X: { total: 'many' } } } });
    expect(bad?.packages[0][1].total).toBeNull();
  });

  it('종목 마스터 일일 갱신 — 작업 보고서 그대로(결과·관문이 판정, 명단 밖 유지는 개수)', () => {
    const sm = parseDataHealth(raw('systemData')).data.symbol_master_daily;
    expect(sm?.dir).toBe('data/state/symbol_master/us_daily');
    const r = sm?.latest?.report;
    expect(r?.result).toBe('APPLIED');
    expect([r?.generation_before, r?.generation]).toEqual([5, 6]);
    expect(r?.items.map((i) => [i.kind, i.ticker, i.basis])).toEqual([
      ['DELISTED', 'OLDCO', 'MASSIVE'],
      ['LISTED', 'NEWCO', 'ROSTER'],
    ]);
    expect(r?.still_listed).toBe(2);
    expect(sm?.recent.map((x) => x.result)).toEqual(['APPLIED', 'GATE_HOLD']);
    // 옛 서버(필드 없음) = null, 모르는 결과 코드는 거부.
    const old = raw('systemData');
    delete old.data.symbol_master_daily;
    expect(parseDataHealth(old).data.symbol_master_daily).toBeNull();
    const bad = raw('systemData');
    bad.data.symbol_master_daily.latest.report.result = 'OK';
    expect(contractPath(() => parseDataHealth(bad))).toBe('$.data.symbol_master_daily.latest.report.result');
  });

  it('잡주 거르개 판정 건강(JUNK_HEALTH) — 서버 문장 · 수 그대로, 기록 없는 시장은 사유, 옛 서버는 null', () => {
    const env = raw('systemData');
    delete env.data.junk_filter;
    expect(parseDataHealth(structuredClone(env)).data.junk_filter).toBeNull();
    env.data.junk_filter = {
      markets: {
        KR: {
          state: 'JUNK_RUN_STALE', warning: true, session: '2026-10-16', observed_at: '2026-10-16T06:40:00.000000Z',
          judged: 40, junk: 2, pass: 5, pass_partial: 3, unjudged: 30, unjudged_ppm: 750000,
          causes: [{ code: 'JUNK_RUN_STALE', words: '잡주 판정 실행이 오래됨', count: 30 }],
          sentence: '판정의 절반 넘게 규칙을 판정하지 못함 — 잡주 판정 실행이 오래됨',
        },
        US: null,
        US_blank_reason: '잡주 거르개 판정 건강 기록이 최근 7일에 없음',
      },
      source: { name: 'runner_alerts', status: 'OK', blank_reason: null },
    };
    const jf = parseDataHealth(env).data.junk_filter;
    expect(jf?.markets.KR?.warning).toBe(true);
    expect(jf?.markets.KR?.causes[0].count).toBe(30);
    expect(jf?.markets.US).toBeNull();
    expect(jf?.blank_reasons.US).toContain('최근 7일');
    // 상태 코드 없는 기록은 경고도 정상도 아님 — 서버 state UNSTATED · warning false 그대로(화면은 '상태 없음').
    const unstated = structuredClone(env);
    unstated.data.junk_filter.markets.KR.state = 'UNSTATED';
    unstated.data.junk_filter.markets.KR.warning = false;
    expect(parseDataHealth(unstated).data.junk_filter?.markets.KR?.state).toBe('UNSTATED');
    const bad = structuredClone(env);
    bad.data.junk_filter.markets.KR.warning = 'yes';
    expect(contractPath(() => parseDataHealth(bad))).toBe('$.data.junk_filter.markets.KR.warning');
  });

  it('종목 마스터 — 판정 불가로 건너뛴 날(보고서 v3)은 원인 코드·세부와 함께, 다음 판정 보고서는 건너뛴 날을 이름 댄다', () => {
    const skipped = raw('systemData');
    const report = skipped.data.symbol_master_daily.latest.report;
    report.result = 'SKIPPED_UNJUDGEABLE';
    report.cause = 'DIRECTORY_COPY_REPLACED';
    report.cause_detail = '보관 사본이 2026-10-08 것';
    skipped.data.symbol_master_daily.recent[0].result = 'SKIPPED_UNJUDGEABLE';
    const r = parseDataHealth(skipped).data.symbol_master_daily?.latest?.report;
    expect([r?.result, r?.cause, r?.cause_detail]).toEqual(['SKIPPED_UNJUDGEABLE', 'DIRECTORY_COPY_REPLACED', '보관 사본이 2026-10-08 것']);
    expect(r?.skipped_days).toEqual([]);
    const later = raw('systemData');
    later.data.symbol_master_daily.latest.report.skipped_days = [{ date: '2026-10-07', cause: 'DIRECTORY_COPY_REPLACED', detail: null }];
    const l = parseDataHealth(later).data.symbol_master_daily?.latest?.report;
    expect(l?.skipped_days.map((s) => [s.date, s.cause])).toEqual([['2026-10-07', 'DIRECTORY_COPY_REPLACED']]);
    expect(l?.cause).toBeNull();
  });

  it('D1 신선도 판정을 화면에 흘리면 거부(러너 몫)', () => {
    const r = raw('systemData');
    r.data.lake.freshness = 'FRESH';
    expect(contractPath(() => parseDataHealth(r))).toBe('$.data.lake.freshness');
  });

  it('로그는 가려진 채 최근 200줄 · 퇴역한 옛 매매 러너 로그는 없음', () => {
    const d = parseLogTail(raw('systemLogs')).data;
    const discord = d.logs.find((l) => l.id === 'discord_bot');
    expect(discord?.lines).toHaveLength(200);
    expect(discord?.lines?.every((l) => l.includes('appkey=***'))).toBe(true);
    expect(d.logs.some((l) => l.id === 'trade_runner')).toBe(false);
  });
});

describe('계좌 표기 — 통화 최소 단위 · 백분율(문자열, 부동소수 없음)', () => {
  it('반올림', () => {
    expect(roundDecimal('1234.567', 2)).toBe('1234.57');
    expect(roundDecimal('0.995', 2)).toBe('1.00');
    expect(roundDecimal('-0.004', 2)).toBe('0.00');
    expect(roundDecimal('7050.00000000000000000001', 0)).toBe('7050');
    expect(roundDecimal('999.5', 0)).toBe('1000');
    expect(roundDecimal('1E+2', 0)).toBeNull();
  });

  it('금액 · 비율', () => {
    expect(amountText('377500', 'KRW')).toBe('377,500원');
    expect(amountText('862.2', 'USD')).toBe('862.20 USD');
    expect(signedAmount('-4000', 'KRW')).toBe('−4,000원');
    expect(signedAmount('17500', 'KRW')).toBe('+17,500원');
    expect(fracPct('0.0486')).toBe('+4.86%');
    expect(fracPct('-0.0133')).toBe('−1.33%');
    expect(fracPct('0.020455')).toBe('+2.05%');
    expect(fracPct('0.15160000000000000001')).toBe('+15.16%');
    expect(fracPct(null)).toBe('—');
  });
});
