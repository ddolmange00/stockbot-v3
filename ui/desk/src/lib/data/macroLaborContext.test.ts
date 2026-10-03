import { describe, expect, it } from 'vitest';
import cases from '../../../../../rust/stock-host/tests/fixtures/semantic/macro_economic_reading_cases.json';
import { ContractError } from './guard';
import { parseMacroEconomicReading } from './macroEconomicReading';

function input(name: string) {
  const fixture = cases.find((row) => row.case === name);
  if (!fixture) throw new Error(`생산 fixture 없음: ${name}`);
  return JSON.parse(JSON.stringify(fixture.item.release_reading.economic_reading));
}

describe('같은 수집 판본의 고용 구성', () => {
  it('공식 생산자의 수준·%p·명목 보수·시간과 반대 해석 제한을 읽는다', () => {
    const labor = parseMacroEconomicReading(input('labor_full'))?.labor;
    expect(labor?.status).toBe('COMPLETE_LEVELS');
    const unemployment = labor?.components.find((row) => row.metric === 'UNEMPLOYMENT_RATE');
    expect(unemployment?.observation?.change).toBe(-.2);
    expect(unemployment?.observation?.changeUnit).toBe('%p');
    const earnings = labor?.components.find((row) => row.metric === 'HOURLY_EARNINGS');
    expect(earnings?.observation?.value).toBe(32.16);
    expect(earnings?.observation?.change).toBe(.5);
    expect(labor?.notes.join(' ')).toContain('고용수요 개선을 확정하지');
    expect(labor?.limits.join(' ')).toContain('명목 평균');
  });
  it('미확인 구성·실제0·0인 직전 보수의 계산 불가를 구분한다', () => {
    const labor = parseMacroEconomicReading(input('labor_partial_zero'))?.labor;
    expect(labor?.status).toBe('PARTIAL');
    expect(labor?.components.find((row) => row.metric === 'UNEMPLOYMENT_RATE')?.observation).toBeNull();
    expect(labor?.components.find((row) => row.metric === 'WEEKLY_HOURS')?.observation?.value).toBe(0);
    expect(labor?.components.find((row) => row.metric === 'HOURLY_EARNINGS')?.observation?.change).toBeNull();
    const missing = parseMacroEconomicReading(input('payroll_growth'))?.labor;
    expect(missing?.status).toBe('NOT_READY');
    expect(missing?.components.every((row) => row.observation === null && row.reason)).toBe(true);
  });
  it('다른 월/조사/단위/수집·새 권한·국면 확정으로 바뀐 표시는 거절한다', () => {
    for (const change of ['period', 'unit', 'survey', 'value', 'capture', 'hash', 'authority', 'regime']) {
      const raw = input('labor_full'), labor = raw.labor_context;
      if (change === 'period') labor.data_period = '2026-08';
      else if (change === 'unit') labor.components[0].observation.unit = '%p';
      else if (change === 'survey') raw.source_receipt.labor_components.components[0].survey = 'CES';
      else if (change === 'value') labor.components[0].observation.value = 0;
      else if (change === 'capture') labor.captured_at_utc = '2026-08-12T12:33:00Z';
      else if (change === 'hash') labor.raw_sha256 = 'other';
      else if (change === 'authority') labor.authority = 'LIVE_DECISION';
      else labor.regime_status = 'RECESSION_CONFIRMED';
      expect(() => parseMacroEconomicReading(raw)).toThrow(ContractError);
    }
  });
});
