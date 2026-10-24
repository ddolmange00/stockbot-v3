/**
 * §18 포트폴리오 — 가드와 표시 계산. 입력은 Rust 생산자 골든(`surface_portfolio.rs` — 실제 쓰기 경로로 채운 상태 폴더를 요청 때 읽은 값)이다.
 */
import { describe, expect, it } from 'vitest';
import { ContractError } from '../../data/contracts';
import { parseRuntimeDetail, runtimePath, type RuntimePortfolioData } from '../../data/runtime';
import { fixtureRuntime } from '../../fixtures/index';
import { ends, shareText } from './ledger';

type Loose = Record<string, any>;

function portfolio(market: 'KR' | 'US'): RuntimePortfolioData {
  const env = parseRuntimeDetail('portfolio', structuredClone(fixtureRuntime('a', { kind: 'portfolio', market })));
  if (env.schema !== 'ui.runtime_portfolio.v1') throw new Error(env.schema);
  return env.data;
}

describe('생산자 골든은 §18 가드를 통과한다(두 시장 같은 깊이)', () => {
  it('국장 — 보유 1, 결함 없음', () => {
    const p = portfolio('KR');
    expect(p.account?.currency).toBe('KRW');
    expect(p.holdings?.length).toBe(1);
    expect(p.defects).toEqual([]);
  });

  it('미장 — 같은 모델, 빈 장부는 0 행이라는 사실(구획이 null 이 아니다)', () => {
    const p = portfolio('US');
    expect(p.account?.currency).toBe('USD');
    expect(p.holdings).toEqual([]);
  });

  it('금액이 10진 문자열이 아니면 계약 불일치(숫자로 받지 않는다)', () => {
    const raw = structuredClone(fixtureRuntime('a', { kind: 'portfolio', market: 'KR' })) as Loose;
    raw.data.allocation.book_at_cost = 10002890;
    expect(() => parseRuntimeDetail('portfolio', raw)).toThrow(ContractError);
  });

  it('주소는 시장 하나씩', () => {
    expect(runtimePath({ kind: 'portfolio', market: 'US' })).toBe('/api/v1/runtime/portfolio?market=US');
  });
});

describe('표시 계산(값을 만들지 않는다)', () => {
  it('bp 정수 → % 표기', () => {
    expect(shareText(9979)).toBe('99.79%');
    expect(shareText(5)).toBe('0.05%');
    expect(shareText(null)).toBe('—');
  });

  it('서버 정렬의 앞 n · 뒤 n 은 겹치지 않는다', () => {
    expect(ends([1, 2, 3], 5)).toEqual({ top: [1, 2, 3], bottom: [] });
    expect(ends([1, 2, 3, 4, 5, 6, 7], 3)).toEqual({ top: [1, 2, 3], bottom: [7, 6, 5] });
  });
});
