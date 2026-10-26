import { describe, expect, it } from 'vitest';
import { goldenEnvelope } from '../../fixtures/index';
import candidateGolden from '../../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_candidate_kr.json';
import positionGolden from '../../../../../../rust/stock-host/tests/fixtures/runtime/golden/runtime_position_kr.json';
import { RUNTIME_SCHEMA, parseRuntimeCandidate, parseRuntimePosition } from '../../data/runtime';
import { candidateStateFacts, codeWords, plainReason, positionGroups, positionHead, scenarioFacts } from './runtimePhone';

type GoldenArg = Parameters<typeof goldenEnvelope>[3];
const NOW = Date.parse('2023-11-14T22:13:21Z');
const position = () => parseRuntimePosition(structuredClone(goldenEnvelope(RUNTIME_SCHEMA.position, 'f1a0c3e5b7d91b03', '2023-11-14T22:13:21Z', positionGolden as GoldenArg))).data.position;
const candidate = () => parseRuntimeCandidate(structuredClone(goldenEnvelope(RUNTIME_SCHEMA.candidate, 'f1a0c3e5b7d91b02', '2023-11-14T22:13:21Z', candidateGolden as GoldenArg))).data.candidate;
/** 화면 글자(값 · 사유)에 개발 글자가 없다 — 시나리오 · 결정 · 의도 id, 무효 식, 정책 판, 진입 기회 코드는 툴팁(hint)에만. */
const DEV = /scn-|dec-|\bi-kr|close <|\.pm\.v|BREAKOUT_RETEST|[a-z]+_[a-z_]+/;
const shown = (fs: { value: string | null; why?: string | null }[]) => fs.map((f) => `${f.value ?? ''}${f.why ?? ''}`).join('\n');

describe('폰 — 러너 서랍(포지션 · 셋업)', () => {
  it('포지션 머리 = 이름 · 손익 크게 · 상태 한 줄; 묶음 = 보유 · 손절과 익절 · (관리 · 존) · 러너 기록, 데스크 표의 칸을 빼지 않는다', () => {
    const p = position();
    const h = positionHead(p);
    expect(h.title).toBe(p.name ?? p.symbol);
    expect(h.line).toMatch(/ · 킬 /);
    const groups = positionGroups(p, NOW, NOW);
    const titles = groups.map((g) => g.title);
    expect(titles[0]).toBe('보유');
    expect(titles[1]).toBe('손절 · 익절');
    expect(titles.at(-1)).toBe('러너 기록');
    const labels = groups.flatMap((g) => g.facts.map((f) => f.label));
    for (const l of ['수량', '평단', '원가', '관리 기준가', '손절 최초 → 현재', 'TP1 guard · TP 선', '주당 위험', '1R', '보호 기한', '청산 주문', '셋업 개정', '진입 결정', '러너 반영 순번 · 행 판', '갱신']) expect(labels).toContain(l);
    const record = groups.at(-1)!.facts;
    expect(record.find((f) => f.label === '진입 결정')?.hint).toBe(`결정 ${p.entry_decision_id}`);
    expect(record.find((f) => f.label === '셋업 개정')?.hint).toContain(p.scenario_id);
    expect(shown(groups.flatMap((g) => g.facts))).not.toMatch(DEV);
  });

  it('셋업 칸 — 진입 기회 · 무효 조건 · 정책 판은 사전 말 또는 "기록 있음", 원문은 툴팁; 상태 기록의 의도 id 도 툴팁', () => {
    const c = candidate();
    const facts = scenarioFacts(c, NOW, NOW);
    expect(facts.map((f) => f.label)).toEqual(expect.arrayContaining(['진입(E)', '목표', '기다리는 것', '만료', '시장 문장', '진입 기회', '무효 조건', '관리 정책']));
    const inv = facts.find((f) => f.label === '무효 조건')!;
    expect(inv.hint).toMatch(/ /);
    expect(facts.find((f) => f.label === '관리 정책')?.hint).toMatch(/^정책 판 /);
    expect(shown(facts)).not.toMatch(DEV);
    const states = candidateStateFacts(c, NOW);
    expect(states.map((f) => f.label)).toEqual(['발견', '관찰 시작', '셋업 준비', '종결', '마지막 결정', '주문', '마지막 미진입', '가격 행동 유형']);
    expect(shown(states)).not.toMatch(DEV);
  });

  it('사유 문장의 괄호 속 파일 · 식별자만 뗀다(문장 전체는 툴팁)', () => {
    expect(plainReason('연계 자산 관계 파일 없음(linked_ideas.json — 데스크 시장 데이터 갱신이 만듦)')).toBe('연계 자산 관계 파일 없음');
    expect(plainReason('러너 상태 읽기 실패(runtime_state 없음)')).toBe('러너 상태 읽기 실패');
    expect(plainReason('값 없음(장 마감 뒤)')).toBe('값 없음(장 마감 뒤)');
    expect(plainReason('(a_b)')).toBe('(a_b)');
  });

  it('코드 여럿 → 사전 말, 모르는 코드는 개수만(원문은 툴팁)', () => {
    expect(codeWords('setup', ['A2_BOX_BREAKOUT', 'ZZ_UNKNOWN'])).toEqual({ text: '박스 돌파 · 설명이 아직 없는 값 1', hint: 'A2_BOX_BREAKOUT · ZZ_UNKNOWN' });
    expect(codeWords('setup', [])).toEqual({ text: null, hint: null });
  });
});
