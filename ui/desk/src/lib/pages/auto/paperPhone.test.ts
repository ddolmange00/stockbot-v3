import { describe, expect, it } from 'vitest';
import { goldenEnvelope } from '../../fixtures/index';
import paperGolden from '../../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_paper_kr.json';
import { CONDITION_ROWS, PAPER_SCHEMA, groupDivergence, parsePaperModel } from './paper';
import { conditionFacts, conditionRow, contestFacts, contestRow, divergenceFacts, divergenceRow, expectedText, unknownFacts, unknownRow } from './paperPhone';

type GoldenArg = Parameters<typeof goldenEnvelope>[3];
const model = () => parsePaperModel(structuredClone(goldenEnvelope(PAPER_SCHEMA, 'f1a0c3e5b7d91b01', '2023-11-14T22:13:21Z', paperGolden as GoldenArg))).data;
const stamp = (iso: string | null) => (iso ? `T${iso.slice(5, 16)}` : '시각 없음');
/** 화면 글자(값 · 사유 · 행 글자)에 개발 글자가 없다 — 식별자 · 원문 JSON · 증권사 TR 은 툴팁(hint)에만. */
const DEV = /[a-z]+_[a-z_]+|[{}]|\b[oi]-p\d|VTTC|\[U\]/;

describe('폰 — 모의투자 한 행 + 시트', () => {
  it('대회 수익률 = 수익률 크게(부호 색) · 총평가 회색 줄 · 조회 시각 작은 줄; 시트는 기간 · 체결 · 매수 · 매도까지(계산식은 툴팁)', () => {
    const d = model();
    const c = d.contest!;
    // 10-28: 규정 기준(1억)은 서버 글자 그대로 옆에 — 계좌 손익의 개설 기준과 다른 잣대.
    expect(contestRow(c, d.currency, stamp)).toEqual({ title: '대회 수익률', aside: '규정 기준 1억', line: '총평가 99,990,000원', value: '−0.01%', tone: 'down', note: expect.stringMatching(/조회$/) });
    const facts = contestFacts(c, d.currency, stamp);
    expect(facts.map((f) => f.label)).toEqual(['대회 수익률', '총평가', '조회 시각', '대회 기간', '기간 안 체결', '매수', '매도']);
    expect(facts[0].hint).toMatch(/tot_evlu_amt/);
    expect(facts.find((f) => f.label === '대회 기간')?.value).toBe('10.12 ~ 11.20');
    for (const f of facts) expect(`${f.value ?? ''}${f.why ?? ''}`).not.toMatch(DEV);
  });

  it('수상 조건 = 지금 값 | 목표, 회색 줄 = 진행 · 상태; 값이 없으면 — 와 상태, 시트는 서버 사유 머리말(원천 경로는 툴팁)', () => {
    const d = model();
    const c = d.contest!;
    const rows = CONDITION_ROWS.map((r) => conditionRow(r, c[r.key], d.currency));
    expect(rows.map((r) => [r.title, r.value, r.note])).toEqual([
      ['매매금액 누계', '31,500원', '목표 500,000,000원'],
      ['매매일수', '2일', '목표 5일'],
      ['매매종목수', '—', '목표 5종목'],
      ['Open API 체결 횟수', '1회', '목표 5회'],
    ]);
    expect(rows[2].line).toBe('계산 불가');
    const sym = conditionFacts(CONDITION_ROWS[2], c.symbols, d.currency);
    expect(sym[0]).toMatchObject({ label: '지금', value: null, why: '대회 종목 목록을 읽지 못함' });
    expect(sym[0].hint).toMatch(/krx_index/);
    const amt = conditionFacts(CONDITION_ROWS[0], c.trade_amount, d.currency);
    expect(amt.find((f) => f.label === '확인 필요')?.value).toMatch(/^규정의/);
    expect(amt.find((f) => f.label === '기준')).toMatchObject({ value: '체결 금액(수량×체결가, 수수료·세금 제외)' });
    for (const f of [...sym, ...amt]) expect(`${f.value ?? ''}${f.why ?? ''}`).not.toMatch(DEV);
  });

  it('확인 필요 주문 · 대사 불일치 — 주문 · 의도 번호와 기대 원문(JSON)은 툴팁, 기대 수량은 n주', () => {
    const d = model();
    const u = d.unknown_orders![0];
    const name = u.name ?? '—';
    expect(unknownRow(u, name, stamp)).toMatchObject({ title: 'SK하이닉스', value: '매수 5주' });
    const uf = unknownFacts(u, name, stamp);
    expect(uf[0].hint).toBe('주문 o-p2');
    const g = groupDivergence(d.reconcile_divergence!);
    const names = g[0].rows.map((r) => r.name ?? '—');
    expect(divergenceRow(g[0], names, stamp)).toMatchObject({ value: '1종목', line: 'SK하이닉스' });
    const gf = divergenceFacts(g[0], names, stamp);
    expect(gf.find((f) => f.label === '기대')).toMatchObject({ value: '5주', hint: '{"qty":5}' });
    expect(gf[0].hint).toBe('pair reconcile');
    for (const f of [...uf, ...gf]) expect(`${f.value ?? ''}${f.why ?? ''}`).not.toMatch(DEV);
  });

  it('기대 원문 표기 — 수량 하나 = n주, 다른 객체 = null(툴팁), 글 = 그대로', () => {
    expect(expectedText('{"qty":5}')).toBe('5주');
    expect(expectedText('{"qty":5,"orders":[]}')).toBeNull();
    expect(expectedText('[1,2]')).toBeNull();
    expect(expectedText('보유 없음')).toBe('보유 없음');
  });
});
