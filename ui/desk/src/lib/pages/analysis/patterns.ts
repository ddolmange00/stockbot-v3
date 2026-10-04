/**
 * 차트 패턴(서버 `overlays.patterns`, 관측 전용) → 그릴 선·표식·범례 글. 순수 함수 — 서버 점을 봉 번호로 옮길 뿐 선을 다시 맞추지 않는다.
 */
import type { Bar } from '../../data/instrument';
import type { ChartPattern, ChartPatterns, PatternLine } from '../../data/patterns';
import { say } from '../../glossary';

/** 선 위 점 — 봉 번호·선 값. */
export interface PatternPt {
  index: number;
  level: number;
}

/** 그릴 패턴 — 두 선의 [시작, 형성, 끝]. 시작→형성 = 실선·음영, 형성→끝 = 점선 연장. */
export interface PatternDraw {
  pattern: ChartPattern;
  upper: [PatternPt, PatternPt, PatternPt];
  lower: [PatternPt, PatternPt, PatternPt];
  label: string;
}

export interface PatternMark {
  index: number;
  above: boolean;
  text: string;
}

function barIndex(bars: readonly Bar[]): Map<string, number> {
  return new Map(bars.map((b, i) => [b.time ? `${b.date} ${b.time}` : b.date, i]));
}

function points(line: PatternLine, index: Map<string, number>): [PatternPt, PatternPt, PatternPt] | null {
  const out: PatternPt[] = [];
  for (const p of line.points) {
    const i = p.at === null ? undefined : index.get(p.at);
    if (i === undefined || p.level === null) return null;
    out.push({ index: i, level: p.level });
  }
  return out.length === 3 ? [out[0], out[1], out[2]] : null;
}

/** 패턴 이름 + 상태 — 화면 말은 사전(`chartPattern`)에서. */
export function patternLabel(p: ChartPattern): string {
  return `${say('chartPattern', p.code)} · ${say('chartPattern', p.state)}`;
}

/** 보이는 봉에 세 점이 모두 있는 패턴만 선으로. */
export function patternDraws(ps: ChartPatterns | null | undefined, bars: readonly Bar[]): PatternDraw[] {
  if (!ps?.items || bars.length === 0) return [];
  const index = barIndex(bars);
  const out: PatternDraw[] = [];
  for (const pattern of ps.items) {
    const upper = points(pattern.upper, index);
    const lower = points(pattern.lower, index);
    if (upper && lower) out.push({ pattern, upper, lower, label: patternLabel(pattern) });
  }
  return out;
}

/** 이탈 봉 표식 — 위로 이탈 = 봉 아래 ▲, 아래로 이탈 = 봉 위 ▼. */
export function patternMarks(ps: ChartPatterns | null | undefined, bars: readonly Bar[]): PatternMark[] {
  if (!ps?.items || bars.length === 0) return [];
  const index = barIndex(bars);
  const out: PatternMark[] = [];
  for (const p of ps.items) {
    const i = p.break?.at ? index.get(p.break.at) : undefined;
    if (i === undefined || !p.break) continue;
    const up = p.break.direction === 'UP';
    out.push({ index: i, above: !up, text: `${say('chartPattern', p.code)} ${up ? '↑' : '↓'}` });
  }
  return out.sort((a, b) => a.index - b.index);
}

/** 범례 한 줄 — 이름·상태·형성 봉·이탈 시점. */
export function patternLegend(p: ChartPattern): string {
  const parts = [patternLabel(p)];
  if (p.formed_at) parts.push(`형성 ${p.formed_at}`);
  if (p.break) parts.push(p.break.bars_ago === 0 ? '마지막 봉에서 이탈' : `${p.break.bars_ago}봉 전 이탈`);
  return parts.join(' · ');
}
