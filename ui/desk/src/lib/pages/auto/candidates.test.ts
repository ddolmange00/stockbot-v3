/** 자동매매 › 후보 화면 말(DESK-1101 §5-4) — 묶음 고르기 · 쪽 · 등급 칸 · 거리 · 상태 · 실행 한 줄 · 근거 값 · 시나리오 사다리. */
import { describe, expect, it } from 'vitest';
import { AI_SELECTION_DETAIL_KR, AI_SELECTION_KR } from '../../fixtures/aiSelection';
import { goldenEnvelope } from '../../fixtures/index';
import { say } from '../../glossary';
import type { AiFact, AiSelectionData, AiSelectionDetail } from '../../data/aiSelection';
import { parseRuntimeDetail } from '../../data/runtime';
import {
  LIST_TABS,
  atrDistanceText,
  distanceText,
  factLabel,
  factValue,
  firstList,
  gateWords,
  gradeCell,
  ladderRows,
  listCount,
  measureValue,
  pageOf,
  rowsOf,
  runText,
  setupGradeText,
  setupText,
  checkLine,
  stateCell,
  stockGradeLine,
  stockGradeText,
  tabOf,
  topLine,
  tradedLine,
  verdictCell,
} from './candidates';

const NOW = Date.parse('2026-11-02T13:00:00Z');
type GoldenArg = Parameters<typeof goldenEnvelope>[3];

function list(): AiSelectionData {
  return parseRuntimeDetail('aiSelection', structuredClone(goldenEnvelope('ui.ai_selection.v1', 'f1a0c3e5b7d91f21', '2026-11-02T13:00:00Z', AI_SELECTION_KR as unknown as GoldenArg))).data as AiSelectionData;
}
function detail(): AiSelectionDetail {
  return parseRuntimeDetail('aiSelectionDetail', structuredClone(goldenEnvelope('ui.ai_selection_detail.v1', 'f1a0c3e5b7d91f22', '2026-11-02T13:00:00Z', AI_SELECTION_DETAIL_KR as unknown as GoldenArg))).data as AiSelectionDetail;
}

describe('목록 · 쪽', () => {
  it('탭은 후보 · 워치리스트 둘, 수는 서버가 센 수(L-1 · L-5, 11-03)', () => {
    const d = list();
    expect(LIST_TABS.map((t) => t.label)).toEqual(['후보', '워치리스트']);
    expect(LIST_TABS.map((t) => listCount(d.counts, t.id))).toEqual([2, 1]);
    expect(tabOf('cand')).toBe('CAND');
    expect(tabOf('watch')).toBe('WATCH');
    // 옛 주소의 묶음 값은 후보로.
    for (const old of ['final', 'rule', 'reject', 'observe']) expect(tabOf(old)).toBe('CAND');
    expect(tabOf('nope')).toBeNull();
  });

  it('고른 목록만 — 서버 순서 그대로, 자동매매 대상 밖(옛 관찰)은 어느 탭에도 없음', () => {
    const d = list();
    // 후보 = 진입가 1.5 ATR 안(자리 받은 이름은 1.7) — AI 최종이 먼저, AI 관심이어도 가까우면 후보(판정은 열).
    expect(rowsOf(d.rows, 'CAND').map((r) => r.instrument_id)).toEqual(['018670', '003690']);
    expect(rowsOf(d.rows, 'WATCH').map((r) => r.instrument_id)).toEqual(['051910']);
    const listed = [...rowsOf(d.rows, 'CAND'), ...rowsOf(d.rows, 'WATCH')].map((r) => r.instrument_id);
    for (const off of ['005690', '024740', 'KR-207940']) expect(listed).not.toContain(off);
    expect(topLine(d, NOW)).toMatchObject({ candidates: 2, watchlist: 1 });
  });

  it('처음 여는 탭 = 후보, 후보가 비고 워치리스트가 있으면 워치리스트', () => {
    expect(firstList({ lists: { candidate: 2, watchlist: 5 } })).toBe('CAND');
    expect(firstList({ lists: { candidate: 0, watchlist: 5 } })).toBe('WATCH');
    expect(firstList({ lists: { candidate: 0, watchlist: 0 } })).toBe('CAND');
  });

  it('쪽 — 20행씩, 범위 밖 쪽은 마지막 쪽', () => {
    const items = Array.from({ length: 45 }, (_, i) => i);
    expect(pageOf(items, 0)).toMatchObject({ page: 0, pages: 3 });
    expect(pageOf(items, 2).items).toEqual([40, 41, 42, 43, 44]);
    expect(pageOf(items, 9).page).toBe(2);
    expect(pageOf([], 0)).toEqual({ items: [], page: 0, pages: 1 });
  });
});

describe('칸', () => {
  it('AI 최종 등급 — 최종 후보는 순위와, 관찰은 서버 까닭의 머리말(전체는 툴팁)', () => {
    const d = list();
    expect(gradeCell(d.rows[0])).toEqual({ text: '최종 후보 1', tip: null, tone: 'final' });
    expect(gradeCell(d.rows[1])).toMatchObject({ text: '관심', tone: 'watch' });
    expect(gradeCell(d.rows[3])).toEqual({ text: 'AI 검수 시간 초과', tip: 'AI 검수 시간 초과 — 규칙대로 진행', tone: 'rule' });
    expect(gradeCell(d.rows[4]).text).toBe('종목 등급 B');
    expect(gradeCell(d.rows[5]).text).toBe('셋업은 섰지만 발견이 후보를 만들지 않음');
  });

  it('AI 판정 열 — 서버 ai_verdict 를 말로: 최종 N위 · 관심 · 반려 · 규칙 · 없음, 툴팁 = AI 한 줄 또는 판정 없는 까닭', () => {
    const d = list();
    expect(verdictCell(d.rows[0])).toEqual({ text: '최종 1위', tip: '20일선 지지 재확인, 기관 5일 순매수 전환', tone: 'final' });
    expect(verdictCell(d.rows[1])).toMatchObject({ text: '관심', tone: 'watch' });
    expect(verdictCell(d.rows[2])).toMatchObject({ text: '없음', tone: 'observe' });
    expect(verdictCell(d.rows[3])).toEqual({ text: '규칙', tip: 'AI 검수 시간 초과 — 규칙대로 진행', tone: 'rule' });
    expect(verdictCell({ ai_verdict: 'REJECT', ai: null, observe: null })).toMatchObject({ text: '반려', tone: 'reject' });
    expect(verdictCell({ ai_verdict: null, ai: null, observe: null }).text).toBe('—');
  });

  it('종목 등급 · 셋업 등급(카드 등급 + 100점 점수)', () => {
    const d = list();
    expect(stockGradeText(d.rows[0])).toBe('S');
    expect(stockGradeText({ stock_grade: 'UNGRADED' })).toBe('등급 없음');
    expect(stockGradeText({ stock_grade: null })).toBe('—');
    expect(setupGradeText(d.rows[0])).toBe('A · 78');
    expect(setupGradeText({ card_grade: null, score_ppm: null })).toBe('—');
  });

  it('진입까지(ATR) — 서버 (현재가 − 진입가)/ATR 를 옆 %와 같은 방향(움직여야 할 쪽)으로', () => {
    // SK가스: 현재가 256,000 · 진입가 252,000 · ATR 6,000 → 서버 +667 → 0.67 ATR 내려야 진입가, 옆 % −1.57%.
    expect(atrDistanceText(667)).toBe('−0.67 ATR');
    expect(distanceText(-157)).toBe('−1.57%');
    expect(atrDistanceText(-2000)).toBe('+2.00 ATR');
    expect(atrDistanceText(0)).toBe('0.00 ATR');
    expect(atrDistanceText(null)).toBeNull();
  });

  it('진입까지 — 서버 bp 를 % 로(부호는 − 기호)', () => {
    expect(distanceText(-157)).toBe('−1.57%');
    expect(distanceText(659)).toBe('+6.59%');
    expect(distanceText(0)).toBe('0.00%');
    expect(distanceText(null)).toBeNull();
  });

  it('상태 — 장부의 단계(서버), 툴팁 = 기다리는 조건(서버 말) · 관문 미리보기', () => {
    const d = list();
    expect(stateCell(d.rows[0])).toMatchObject({ text: '진입 대기', hot: false });
    expect(stateCell(d.rows[0]).tip).toContain('오늘 세션에 진입 대기 걸림');
    // 관문이 막은 신호 = 관문 막힘(거래될 수 없음 — 리드 11-01).
    expect(stateCell(d.rows[1])).toMatchObject({ text: '관문 막힘', hot: false });
    expect(stateCell(d.rows[2])).toMatchObject({ text: '보유', hot: false });
    expect(stateCell(d.rows[3])).toEqual({ text: '관찰', hot: false, tip: '후보가 레지스트리에서 사라져 목록에서 빠짐' });
  });

  it('셋업 이름 — 데스크 용어집이 먼저(다른 화면과 같은 이름), 없으면 서버 이름', () => {
    expect(setupText({ setup: 'PB_PULL', setup_name: '서버 이름' })).toBe('스윙 눌림 분할 진입');
    expect(setupText({ setup: 'PB_NEW', setup_name: '새 셋업' })).toBe('새 셋업');
    expect(setupText({ setup: null, setup_name: null })).toBe('—');
  });
});

describe('맨 위 한 줄 · 실행', () => {
  it('후보 N · 워치리스트 M · AI 분석 시각(KST) · 일부 미완 · 시장 판독 요지', () => {
    const d = list();
    const t = topLine(d, NOW);
    expect(t).toMatchObject({ candidates: 2, watchlist: 1 });
    expect(t.run).toBe('AI 분석 21:41 · 일부 검수 못 함 1');
    expect(t.regime).toBe('위험 회피');
    expect(t.read).toBe('외국인 현물 매도가 5일째이고 풋 미결제가 줄어 하방 방어 수요가 약합니다.');
  });

  it('실행이 없으면 "아직 AI 분석 없음", 도는 중이면 시작 시각', () => {
    const d = list();
    expect(runText({ ...d, run: null, running: null, status: 'NONE' }, NOW)).toBe('아직 AI 분석 없음');
    expect(runText({ ...d, run: null, status: 'RUNNING', running: { status: 'RUNNING', started_at: '2026-11-02T12:50:00Z', finished_at: null, eligible: null, reviewed: null, reused: null, missing: null } }, NOW)).toBe('AI 분석 중 · 21:50 시작');
    expect(runText({ ...d, status: 'COMPLETE', running: { status: 'RUNNING', started_at: '2026-11-02T12:50:00Z', finished_at: null, eligible: null, reviewed: null, reused: null, missing: null } }, NOW)).toBe('AI 분석 21:41 · 다시 분석 중');
    // 끝 기록 없이 오래된 실행 — "분석 중" 이 아니라 멈춤(서버 판정 `stalled`).
    const stalled = { status: 'RUNNING', started_at: '2026-11-02T08:00:00Z', finished_at: null, eligible: null, reviewed: null, reused: null, missing: null };
    expect(runText({ ...d, run: null, running: null, stalled, status: 'NONE' }, NOW)).toBe('AI 분석 멈춤 · 17:00 시작, 끝 기록 없음');
  });
});

describe('상세', () => {
  it('근거 값 — 코드가 값이면 용어집 말, 종목 이야기 항목은 용어집 이름', () => {
    const f = (over: Partial<AiFact>): AiFact => ({ label: 'x', value: 'v', source: 's', as_of: null, item: null, code: null, ...over });
    expect(factValue(f({ value: 'PB_PULL — 눌림', code: { kind: 'SETUP', code: 'PB_PULL', codes: [] } }), NOW)).toBe('스윙 눌림 분할 진입');
    expect(factValue(f({ code: { kind: 'STRATEGIES', code: null, codes: ['S06@1.6.0', 'S12@1.6.0'] } }), NOW)).toBe('스윙 추세 추종 · 구조 눌림');
    expect(factValue(f({ code: { kind: 'GATE', code: 'REFUSED', codes: [] } }), NOW)).toBe('막힘');
    expect(factValue(f({ code: { kind: 'REGIME', code: 'RISK_ON', codes: [] } }), NOW)).toBe('위험 선호');
    expect(factValue(f({ value: '1,234원' }), NOW)).toBe('1,234원');
    expect(factLabel(f({ label: '종목 이야기 항목', item: 'earn_growth' }))).toBe('실적 성장(영업이익 전년 대비)');
    expect(factLabel(f({ label: '20일 이동평균' }))).toBe('20일 이동평균');
  });

  it('시나리오 사다리 — 가격 높은 순, AI 가 옮긴 칸(서버 changed)만 검사 뒤 값과 지금 값, 분할은 그대로', () => {
    const d = detail();
    const rows = ladderRows(d.scenario, d.row.current?.price ?? null);
    expect(rows.map((r) => r.label)).toEqual(['목표 2', '목표 1', '현재가', '진입', '분할 1', '무효', '손절']);
    expect(rows.map((r) => r.price)).toEqual(['285,000', '268,000', '256,000', '252,000', '247,000', '241,000', '228,500']);
    expect(rows.find((r) => r.key === 'stop')!.was).toBe('230,000');
    expect(rows.find((r) => r.key === 'entry')!.was).toBeNull();
    // 같은 값을 고른 목표 1 은 지금 값을 따로 적지 않는다.
    expect(rows.find((r) => r.key === 'tp0')!.was).toBeNull();
    // 조정이 없으면(검사 기록 없음 · 검수 없음) 시나리오 값만.
    const plain = ladderRows({ ...d.scenario, after: null, changed: [] }, null);
    expect(plain.map((r) => r.label)).toEqual(['목표', '진입', '분할 1', '무효', '손절']);
    expect(plain.every((r) => r.was === null)).toBe(true);
    expect(checkLine(d.scenario)).toBe('손절폭 9.33% · 손익비 1 : 0.67 · 무효선 여유 0.92 ATR');
    // 러너가 진입하는 시나리오 한 줄 — 서버의 손절폭 · 손익비(조정 검사 값이 아니라 시나리오 자신의 값).
    expect(tradedLine(d.scenario)).toEqual({ text: '진입 252,000 · 손절 230,000(−8.7%) · 무효 241,000 · 손익비 1 : 0.73', tip: '손절폭 = (진입 − 손절) ÷ 진입' });
    // 목표 없는 추적 청산 — 손익비 없이, 사유는 툴팁.
    const trail = { ...d.scenario, before: { ...d.scenario.before, targets: [], rr1: null, rr1_blank_reason: '시나리오에 목표가 없음 — 추적 청산이라 손익비 없음' } };
    expect(tradedLine(trail)!.text).toBe('진입 252,000 · 손절 230,000(−8.7%) · 무효 241,000');
    // 어긴 규칙의 가격은 서버가 가격 표기로 적어 온다.
    expect(d.scenario.failures[0].text).toBe('진입−무효선 11,000 < 1.00 ATR (12,000)');
  });

  it('러너 관문 미리보기 — 판정 · 막은 자리 · 사유 · 조건(사유 레지스트리 · 용어집 말)', () => {
    expect(gateWords({ verdict: 'PASS', codes: 'PASS' })).toBe('통과(중재 전)');
    const words = gateWords({ verdict: 'REFUSED', codes: 'GATE_4;CAPITAL_DENY;GATE_AI_NOT_FINAL' })!;
    expect(words.startsWith('막힘 · 크기 게이트 · ')).toBe(true);
    expect(words.endsWith('AI 최종 후보 아님')).toBe(true);
    expect(words).not.toMatch(/GATE_|CAPITAL_DENY/);
    expect(gateWords(null)).toBeNull();
  });

  it('AI 관문 코드 · 결정 링크 표지는 한국어(사유 레지스트리 · tapeNumber)', () => {
    expect(say('gateCondition', 'GATE_AI_NOT_FINAL').startsWith('AI 최종 후보 아님')).toBe(true);
    expect(say('tapeNumber', 'ai_final')).toBe('AI 최종 후보');
    expect(say('tapeNumber', 'ai_final_rank')).toBe('AI 최종 후보 순위');
    expect(say('tapeNumber', 'ai_final_conf_high')).toBe('AI 확신 높음');
    expect(say('tapeNumber', 'ai_not_final_watch')).toBe('AI 관심 — 새 진입 없음');
    expect(say('tapeNumber', 'ai_fallback_rule__AI_NO_FILE')).toBe('AI 검수 없음(이 세션 AI 선정 파일 없음) — 규칙대로');
    expect(say('tapeNumber', 'ai_fallback_rule__AI_TIMEOUT')).toBe('AI 검수 없음(시간 초과) — 규칙대로');
  });

  it('등급 근거 · 점수 카드 지표', () => {
    const d = detail();
    expect(stockGradeLine(d.grades.stock)).toBe('점수 86% · 아는 칸 92%');
    expect(measureValue(d.grades.card.measures[1])).toBe('충족 80% · 가중 30%');
    expect(measureValue(d.grades.card.measures[2])).toBe('읽지 못함 · 가중 20%');
  });
});
