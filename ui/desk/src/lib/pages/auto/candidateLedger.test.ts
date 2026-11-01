/**
 * 후보 장부(DESK-1101-RUN P1-2) — 세 화면(자동매매 › 후보 · 브리핑 러너 후보 · 종목 화면)이 같은 종목에 같은 숫자를 적는다. 견본 = 서버
 * 시험과 같은 모양의 손 견본(`fixtures/aiSelection.ts`)을 각 화면이 묻는 대로(시장 전체 · `stages` · `symbol`) 받아 각 화면의 고르기로 행을 찾는다.
 */
import { describe, expect, it } from 'vitest';
import type { AiSelectionData } from '../../data/aiSelection';
import type { RuntimeRequest } from '../../data/runtime';
import { parseRuntimeDetail } from '../../data/runtime';
import { fixtureRuntime } from '../../fixtures/index';
import { BRIEF_STAGES, briefMeta, briefRows, ledgerCells, rowOf, stageStep } from './candidateLedger';
import { rowsOf, stateCell } from './candidates';

const read = (req: RuntimeRequest) => parseRuntimeDetail('aiSelection', structuredClone(fixtureRuntime('a', req))).data as AiSelectionData;

describe('세 화면 · 같은 행', () => {
  it('SK가스 — 후보 표 · 브리핑 · 종목 화면의 단계 · 진입가 · 현재가 · 거리 · 등급 · 이유가 같다', () => {
    const page = read({ kind: 'aiSelection', market: 'KR' });
    const brief = read({ kind: 'aiSelection', market: 'KR', stages: BRIEF_STAGES });
    const stock = read({ kind: 'aiSelection', market: 'KR', symbol: '018670' });
    const onPage = rowsOf(page.rows, 'FINAL').find((r) => r.symbol === '018670');
    const onBrief = briefRows(brief.rows).find((r) => r.symbol === '018670');
    const onStock = rowOf(stock.rows, '018670');
    expect(onPage && onBrief && onStock).toBeTruthy();
    const cells = ledgerCells(onPage!);
    expect(ledgerCells(onBrief!)).toEqual(cells);
    expect(ledgerCells(onStock!)).toEqual(cells);
    expect(cells).toEqual({
      stage: '진입 대기',
      hot: false,
      entry: '252,000',
      current: '256,000',
      distance: '−1.57%',
      card: 'A',
      stock: 'S',
      ai: '최종 후보 1',
      reason: '눌림 매수 · 강점 실적 성장, 시간대 거래량 배수 · 오늘 세션에 진입이 무장됨, 진입가까지 −1.57%',
    });
    // 후보 표의 상태 칸도 같은 단계 말.
    expect(stateCell(onPage!).text).toBe(cells.stage);
    // 셋업 둘(눌림 · 돌파) = 종목 한 행(정민님 "SK가스 4줄").
    expect(page.rows.filter((r) => r.symbol === '018670')).toHaveLength(1);
    expect(onPage!.setups).toHaveLength(2);
  });

  it('보유 · 관찰 종목도 후보 표와 종목 화면이 같은 칸', () => {
    const page = read({ kind: 'aiSelection', market: 'KR' });
    for (const symbol of ['051910', '024740', '207940']) {
      const stock = read({ kind: 'aiSelection', market: 'KR', symbol });
      const a = rowOf(page.rows, symbol);
      const b = rowOf(stock.rows, symbol);
      expect(a && b).toBeTruthy();
      expect(ledgerCells(b!)).toEqual(ledgerCells(a!));
    }
  });
});

describe('브리핑', () => {
  it('진입할 수 있는 단계만(서버 거름), 진입가까지 가까운 순, 머리 = 서버 단계 수', () => {
    const brief = read({ kind: 'aiSelection', market: 'KR', stages: BRIEF_STAGES });
    expect(briefRows(brief.rows).map((r) => r.symbol)).toEqual(['018670', '003690']);
    expect(briefMeta(brief.counts)).toBe('진입 대기 1 · 신호 1');
  });
});

describe('이유 한 줄 · 단계 줄', () => {
  it('모든 행에 서버의 이유 한 줄 — 비지 않고 코드가 없다', () => {
    const page = read({ kind: 'aiSelection', market: 'KR' });
    for (const r of page.rows) {
      expect(r.reason_line.length).toBeGreaterThan(0);
      expect(r.reason_line).not.toMatch(/[A-Z]+_[A-Z]/);
    }
  });

  it('단계 줄의 자리 — 파이프라인은 제 자리, 곁가지는 멈춘 자리', () => {
    expect(stageStep('OBSERVE')).toEqual({ at: 0, stopped: false });
    expect(stageStep('HELD')).toEqual({ at: 6, stopped: false });
    expect(stageStep('AI_WATCH')).toEqual({ at: 2, stopped: true });
    expect(stageStep('AI_REJECT')).toEqual({ at: 2, stopped: true });
    expect(stageStep('GATE_REFUSED')).toEqual({ at: 3, stopped: true });
  });
});
