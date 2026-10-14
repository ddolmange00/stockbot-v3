import { describe, expect, it } from 'vitest';
import doc from './generated/reasons.v1.json';
import { NO_TRADE_REASONS } from './data/runtime';
import { term } from './glossary';
import { reportSay } from './glossary-report';
import { conditionView, inputName, parseReasonText, reasonByCode, reasonCount, reasonEntry, reasonTerm, registryStatus, sourceText } from './reasons.svelte';

describe('사유 사전(rust/stock-reasons 생성본)', () => {
  it('스키마와 행을 읽었다', () => {
    expect(doc.schema).toBe('reasons.v1');
    // vitest setup(registry.setup.ts)이 생성 사전을 넣었다 — 화면은 부팅 때 정적 자산으로 받는다.
    expect(registryStatus()).toBe('ready');
    expect(reasonCount()).toBe(doc.reasons.length);
    expect(reasonCount()).toBeGreaterThan(0);
  });

  it('미진입 사유 와이어 목록 = 레지스트리 닫힌 목록(순서까지)', () => {
    const registry = doc.reasons.filter((r) => r.owner === 'no_trade').map((r) => r.code);
    expect(registry).toEqual([...NO_TRADE_REASONS]);
  });

  it('용어집 noTrade · 리포트 원인은 레지스트리를 읽는다', () => {
    expect(term('noTrade', 'CAPITAL_DENY')).toEqual({ text: '자본 거부', code: 'CAPITAL_DENY', known: true });
    expect(term('noTrade', 'ENTRY_HELD')?.known).toBe(true);
    expect(reportSay('cause', 'REPORT_EXPIRED')).toEqual({ text: '처리되지 않고 만료됨', code: 'REPORT_EXPIRED', known: true });
    expect(reportSay('cause', 'FEATURE_UNDEFINED').known).toBe(true);
    expect(reportSay('cause', 'QUEUE_FULL').known).toBe(true);
  });

  it('인자 자리를 생산자 인자로 채운다 — 입력 이름 · 수 · 중첩 사유', () => {
    const partial = reasonTerm({ owner: 'feature', code: 'INPUT_PARTIAL', args: { input: 'kr_flow', have: 3, want: 5 } });
    expect(partial).toMatchObject({ text: `${inputName('kr_flow')} 일부만`, known: true, complete: true });
    expect(partial.detail).toContain('있음 3');
    expect(partial.detail).toContain('필요 5');
    // 품질로만 판정한 일부(수 없음)도 완전한 문장.
    expect(reasonTerm({ owner: 'feature', code: 'INPUT_PARTIAL', args: { input: 'kr_flow' } })).toMatchObject({ text: `${inputName('kr_flow')} 일부만`, complete: true });
    // 코드만 온 원인 인자는 같은 사유의 형제 인자(input)로 자리를 채운다 — 판단 층 기록 UNKNOWN_PASSED{row,atom,cause,input}.
    const passed = reasonTerm({ owner: 'judge', code: 'UNKNOWN_PASSED', args: { row: 'g20', atom: 'after_h_breach', cause: 'INPUT_MISSING', input: 'bars_m1' } });
    expect(passed.text).toBe(`${inputName('bars_m1')} 없음 — 판단 못 한 조건을 지나 매도 통과`);
    expect(passed.complete).toBe(true);
    // 자기 자신을 원인으로 가리켜도 되풀이하지 않는다.
    expect(reasonTerm({ owner: 'judge', code: 'UNKNOWN_PASSED', args: { row: 'g20', atom: 'x', cause: 'UNKNOWN_PASSED' } }).complete).toBe(false);
    const unjudged = reasonTerm({
      owner: 'judge',
      code: 'UNJUDGED',
      args: { machine: 'exit', row: 'x2e', atoms: ['after_h_breach'], causes: [{ owner: 'feature', code: 'INPUT_MISSING', args: { input: 'bars_m1' } }] },
    });
    expect(unjudged.known).toBe(true);
    expect(unjudged.text).toContain('x2e');
    expect(unjudged.detail).toContain(`${inputName('bars_m1')} 없음`);
  });

  it('없는 인자는 숨기지 않고 드러낸다 · 모르는 코드는 원문 그대로', () => {
    const t = reasonTerm({ owner: 'feature', code: 'INPUT_STALE', args: { input: 'quote' } });
    expect(t.complete).toBe(false);
    expect(t.text).toContain('(인자 없음)');
    expect(reasonTerm({ owner: 'judge', code: 'NOT_A_CODE' })).toMatchObject({ text: 'NOT_A_CODE', known: false });
    expect(reasonEntry('no_such_owner', 'UNJUDGED')).toBeNull();
  });

  it('원천 칸 = 레지스트리 원천 이름(G8), 이름 없는 id 는 세기만', () => {
    expect(sourceText('opendart_company+kis_sector_taxonomy')).toBe('전자공시 기업 개황 · KIS 업종 분류');
    expect(sourceText('opendart_company+no_such_source')).toBe('전자공시 기업 개황 · 이름 없는 원천 1');
    expect(sourceText(null)).toBe('—');
  });

  it('글 형식(Rust ReasonRef::parse_text 의 짝) — 코드 · 정수 인자 · 글 인자, 형식 밖은 null(문장으로 둠)', () => {
    expect(parseReasonText('SCAN_SCREEN_HISTORY_SHORT{have=20,need=25}')).toEqual({ code: 'SCAN_SCREEN_HISTORY_SHORT', args: { have: 20, need: 25 } });
    expect(parseReasonText('SCAN_MARKET_CAP_NOT_LISTED{as_of=2026-10-13}')).toEqual({ code: 'SCAN_MARKET_CAP_NOT_LISTED', args: { as_of: '2026-10-13' } });
    expect(parseReasonText('SCAN_SCREEN_WINDOW_UNREADABLE')).toEqual({ code: 'SCAN_SCREEN_WINDOW_UNREADABLE', args: {} });
    expect(parseReasonText('스캔 봉 없음')).toBeNull();
    expect(parseReasonText('A{x=1,x=2}')).toBeNull();
    expect(parseReasonText('A{x=1=2}')).toBeNull();
    expect(parseReasonText('A{x}')).toBeNull();
  });

  it('조건 문자열(미진입 행의 빠진 조건) — 사전 말, 생산자 설명 · 원 코드는 툴팁, 모르는 조건은 원문', () => {
    const plain = conditionView('TRUTH_MISSING: 잔고 대조 행 없음');
    expect(plain).toMatchObject({ text: '브로커 대조 기록 없음', known: true });
    expect(plain.tip).toContain('잔고 대조 행 없음');
    expect(plain.tip).toContain('원 코드 TRUTH_MISSING');
    expect(conditionView('스캔 봉 없음')).toMatchObject({ text: '스캔 봉 없음', known: false });
    // 관문 결함(de 722b6ad7d) — 생성 사전(reasons.v1.json)을 다시 만든 뒤에 있는 코드. 확인 칸 이름은 말로, 진단 문장은 툴팁.
    const parity = conditionView("PLAN_GATE_PARITY{row=g4,check=Vi}: left undecided (VI_UNKNOWN) where the planner's check refuses nothing");
    expect(parity.known).toBe(true);
    expect(parity.text).not.toContain('PLAN_GATE');
    expect(parity.tip).toContain('어긋난 확인 변동성 완화 장치');
    expect(parity.tip).toContain('행 g4');
    expect(parity.tip).toContain('left undecided');
  });

  it('소유 없는 철자는 한 소유만 가질 때만 옮긴다', () => {
    const holders = new Map<string, Set<string>>();
    for (const r of doc.reasons) holders.set(r.code, (holders.get(r.code) ?? new Set<string>()).add(r.owner));
    for (const [code, owners] of holders) {
      if (owners.size === 1) expect(reasonByCode(code)?.code, code).toBe(code);
      else expect(reasonByCode(code), code).toBeNull();
    }
  });
});
