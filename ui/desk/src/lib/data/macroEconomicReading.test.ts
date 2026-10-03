import { describe, expect, it } from 'vitest';
import cases from '../../../../../rust/stock-host/tests/fixtures/semantic/macro_economic_reading_cases.json';
import sameCapture from '../../../../../rust/stock-host/tests/fixtures/analysis/sources/company_macro_same_capture_case.json';
import { parseMacroEconomicReading } from './macroEconomicReading';
import { ContractError } from './guard';

describe('경제 관측과 조건부 경로의 생산자 계약', () => {
  it('실제 연구 API의 새 공식값은 직전 월 결측과 수집 근거를 그대로 표시한다', () => {
    const factor = sameCapture.research_document.macro_review.factors.find((row) => row.kind === 'CPI')!;
    const parsed = parseMacroEconomicReading(factor.economic_reading)!;
    expect(parsed.status).toBe('OBSERVED_FACTOR');
    expect(parsed.observation?.value).toBe(.3);
    expect(parsed.observation?.previous).toBeNull();
    expect(parsed.observation?.previousPeriod).toBeNull();
    expect(parsed.observation?.priorReason).toBeTruthy();
    expect(parsed.capturedAt).toBe('2026-08-12T13:12:00Z');
    expect(parsed.receiptHash).toBe('d'.repeat(64));
  });
  it('새 영수증에 없는 옛 비교치를 표시값으로 끼워 넣지 못한다', () => {
    const factor = sameCapture.research_document.macro_review.factors.find((row) => row.kind === 'CPI')!;
    const reading: any = structuredClone(factor.economic_reading);
    reading.observation.previous_current_series = .4;
    reading.observation.previous_period = '2026-06';
    reading.observation.previous_unavailable_reason = null;
    expect(() => parseMacroEconomicReading(reading)).toThrow(ContractError);
  });
  it('Python 공식 생산자·원장에서 계산한 관측과 실제 0·부족을 그대로 읽는다', () => {
    for (const fixture of cases) {
      const reading = parseMacroEconomicReading(fixture.item.release_reading.economic_reading);
      expect(reading?.eventId).toBe(fixture.event_id);
      if (fixture.case === 'payroll_zero') expect(reading?.observation?.value).toBe(0);
      if (fixture.case === 'cpi') {
        expect(reading?.observation?.value).toBe(.2);
        expect(reading?.observation?.previous).toBe(.4);
        expect(reading?.observation?.text).toContain('가격 하락을 뜻하지');
      }
      if (fixture.case === 'missing_receipt') {
        expect(reading?.status).toBe('NOT_READY'); expect(reading?.observation).toBeNull(); expect(reading?.reason).toBeTruthy();
      }
    }
  });
  it('새 권한·정책·단위·원입력 혼합과 근거 없이 충족으로 바뀐 상태를 거절한다', () => {
    for (const change of ['authority', 'policy', 'unit', 'value', 'status', 'unsafe_link']) {
      const reading = structuredClone(cases[0].item.release_reading.economic_reading);
      if (change === 'authority') reading.authority = 'LIVE_DECISION';
      else if (change === 'policy') reading.rule_version = 'future';
      else if (change === 'unit') reading.observation!.unit = '% YoY';
      else if (change === 'value') reading.observation!.value = 999;
      else if (change === 'unsafe_link') reading.definition!.definition_url = 'javascript:alert(1)';
      else reading.status = 'NOT_READY';
      expect(() => parseMacroEconomicReading(reading)).toThrow(ContractError);
    }
  });
});
