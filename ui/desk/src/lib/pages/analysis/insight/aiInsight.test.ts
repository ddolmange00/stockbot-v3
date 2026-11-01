/**
 * AI 인사이트 화면(DESK-1101 P2-3, 시안 A) — 손 견본(`ai_insight_done.json`)을 계약 가드로 읽어 말 · 경로 좌표를 확인하고, 서버 렌더
 * (`svelte/server`)로 상태별(끝남 · 작성 중 · 실패 · 없음 · 폰) 화면 글을 확인한다: 판단은 한국어, 근거 id · 영어 코드 · 모델 이름 없음.
 */
import { afterEach, describe, expect, it } from 'vitest';
import { render } from 'svelte/server';
import doneFixture from '../../../data/__fixtures__/ai_insight_done.json';
import { parseAiInsight, type AiInsightData } from '../../../data/aiInsight';
import { viewport } from '../../../shell/viewport.svelte';
import AiInsight from './AiInsight.svelte';
import { InsightTracker } from './insight.svelte';
import { levelPrice, levelText, pathModel, rewardRiskText, stanceTone, stanceWord, stepIndex, stepLine, verdictWord } from './insightView';

type Loose = Record<string, any>;
const raw = (): Loose => structuredClone(doneFixture) as Loose;
const data = (r: Loose = raw()): AiInsightData => parseAiInsight(r).data;
const html = (d: AiInsightData): string => {
  const tracker = new InsightTracker();
  tracker.data = d;
  return render(AiInsight, { props: { tracker } }).body;
};
const text = (h: string) => h.replace(/<!--[^>]*-->/g, '').replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ');

afterEach(() => {
  viewport.narrow = false;
});

describe('AI 인사이트 말 · 좌표(insightView)', () => {
  it('판단 · 관점은 한국어로, 모르는 코드는 원문 그대로 known=false', () => {
    expect(verdictWord('WAIT')).toEqual({ text: '기다림', known: true });
    expect(stanceWord('SPLIT_BUY').text).toBe('분할 매수');
    expect(stanceTone('SPLIT_BUY')).toBe('buy');
    expect(stanceTone('AVOID')).toBe('avoid');
    expect(verdictWord('MAYBE')).toEqual({ text: 'MAYBE', known: false });
  });

  it('레벨 · 손익비 · 단계는 서버 값을 옮기기만 한다', () => {
    const ins = data().insight!;
    expect(levelText(ins.views[1].entry)).toBe('1,290,000–1,310,000');
    expect(levelText(ins.views[1].stop)).toBe('1,236,000');
    expect(levelText(null)).toBe('—');
    expect(levelPrice(ins.views[1].entry)).toBe('1,310,000');
    expect(rewardRiskText(2.84)).toBe('1 : 2.8');
    expect(rewardRiskText(null)).toBe('—');
    expect(stepIndex('REWRITING')).toBe(stepIndex('CHECKING'));
    expect(stepLine('WRITING', null, 168)).toBe('자료 168개를 읽고 쓰는 중');
    expect(stepLine('QUEUED', 2, null)).toBe('대기 2번째');
  });

  it('경로 — 종가 꺾은선 · 지금 점 · 진입 → 목표 점선, 레벨 선은 위에서 아래로, 이름표는 겹치지 않게', () => {
    const ins = data().insight!;
    const m = pathModel(ins, 640, 240);
    expect(m.closes.split(' ')).toHaveLength(5);
    expect(m.now).not.toBeNull();
    expect(m.plan?.split(' ')).toHaveLength(3);
    // 스윙 시나리오 3줄 + 중장기 손절 · 목표 2줄(같은 가격 없음).
    expect(m.lines.map((l) => l.label)).toEqual(['중장기 목표 1,900,000', '스윙 목표 1 1,520,000', '스윙 진입 1,310,000', '스윙 손절 1,236,000', '중장기 손절 1,120,000']);
    expect(m.lines.map((l) => l.tone)).toEqual(['tp', 'tp', 'entry', 'sl', 'sl']);
    for (let i = 1; i < m.lines.length; i++) expect(m.lines[i].labelY - m.lines[i - 1].labelY).toBeGreaterThanOrEqual(12);
    // 모든 선과 종가가 그림 안.
    for (const l of m.lines) expect(l.y).toBeGreaterThanOrEqual(0);
    for (const l of m.lines) expect(l.y).toBeLessThanOrEqual(240);
  });
});

describe('AI 인사이트 화면(서버 렌더)', () => {
  it('끝난 분석 — 결론 · 관점 비교표 · 시나리오 · 위험 · 확인, 근거 id · 영어 코드 · 모델 이름 없음', () => {
    const h = html(data());
    const t = text(h);
    expect(t).toContain('기다림');
    expect(t).toContain('지금 사지 않음 · 확신 중간');
    expect(t).toContain('AI 분석');
    expect(h.match(/<tr>/g)?.length).toBe(4);
    expect(t).toContain('분할 매수');
    expect(t).toContain('1 : 2.8');
    expect(t).toContain('근거 2');
    expect(t).toContain('반대 논거');
    expect(t).toContain('진입 전 확인');
    expect(t).toContain('봇과 일부 다름');
    expect(t).toContain('다시 분석');
    for (const code of ['WAIT', 'AVOID', 'SPLIT_BUY', 'INTRADAY', 'SWING', 'POSITION', 'SUPPORT_BAND', 'TRD-', 'L0', 'Opus', 'claude', 'Sonnet']) {
      expect(t, code).not.toContain(code);
    }
  });

  it('작성 중 — 진행 단계와 자료 수, 지난 저장본은 그대로, 단추 없음', () => {
    const r = raw();
    r.data.request = { ...r.data.request, state: 'WRITING', completed_at: null, stage_started_at: '2026-11-01T23:39:30.000000Z', facts_count: 171 };
    const t = text(html(data(r)));
    expect(t).toContain('대기열 자료 묶기 작성 검사 완료');
    expect(t).toContain('자료 171개를 읽고 쓰는 중');
    expect(t).toContain('기다림');
    expect(t).not.toContain('다시 분석');
  });

  it('실패 — 원인을 말로(사유 사전), 코드 글자 없음', () => {
    const r = raw();
    r.data.request = { ...r.data.request, state: 'FAILED', requested_at: '2026-11-02T00:10:00.000000Z', completed_at: '2026-11-02T00:11:00.000000Z', failure: { code: 'REPORT_CHECK_FAILED', detail: 'AI_CHECK_FAILED: 검사 뒤 빈 칸 bear_case' } };
    const t = text(html(data(r)));
    expect(t).toContain('분석 실패 — AI 답이 검사를 통과하지 못함');
    expect(t).not.toContain('REPORT_CHECK_FAILED');
  });

  it('아직 없음 — 사유 한 줄과 [AI 분석 요청], 남은 예산', () => {
    const r = raw();
    r.data.insight = null;
    r.data.insight_blank_reason = '이 종목의 AI 인사이트가 아직 없음';
    const t = text(html(data(r)));
    expect(t).toContain('이 종목의 AI 인사이트가 아직 없음');
    expect(t).toContain('AI 분석 요청');
    expect(t).toContain('이번 달 남은 AI 예산 $198.16');
  });

  it('분석 뒤 봇 후보가 되면 그 사유를 보인다', () => {
    const r = raw();
    r.data.insight.basis.current = false;
    r.data.insight.basis.current_reason = '분석 뒤 봇 후보가 됨 — 눌림 매수 — 지지 띠에서 분할';
    expect(text(html(data(r)))).toContain('분석 뒤 봇 후보가 됨');
  });

  it('폰 — 같은 덩어리를 세로로, 비교표는 관점마다 한 줄', () => {
    viewport.narrow = true;
    const h = html(data());
    expect(h).not.toContain('<table');
    expect(h.match(/class="prow[\s"]/g)?.length).toBe(3);
    const t = text(h);
    expect(t).toContain('단타');
    expect(t).toContain('진입 1,310,000 · 손절 1,236,000 · 목표 1,520,000 · 1 : 2.8');
  });
});
