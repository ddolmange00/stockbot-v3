/**
 * 차트 축 표지 정리(2026-10-14 개편, 명세 문제 1 — 245,091–270,242 사이 한 띠에 표지 다섯이 포개져 숫자가 안 읽혔다).
 * 같은 가격대(차트 높이에서 18px 안)에 놓이는 레벨은 한 선·한 표지로 합친다: 이름표 = 이름을 " · " 로 이은 것, 선의 성격 = 가장 무거운
 * 것(손절 > 걸린 매도 > 진입 > 목표 > 평단 > 다리 > 추격 > 패턴 > 참고 > 손절선 가까움). 값은 서버 레벨 그대로 — 합친 선의 가격은 그 묶음에서 가장 무거운 레벨의 가격.
 * 픽셀 대신 가격으로 근사한다: 봉 전체의 고저 범위 × (18 / 차트 높이). 화면 해석이 아니라 그리기 정리일 뿐이다.
 */
import type { Bar } from '../../data/instrument';
import type { Level } from './CandleChart.svelte';

/** 무거운 순서(앞이 이긴다). */
const WEIGHT: readonly Level['tone'][] = ['stop', 'resting', 'entry', 'target', 'avg', 'leg', 'chase', 'pattern', 'ref', 'near'];

/** 같은 표지로 합치는 최소 간격(px). */
export const MERGE_PX = 18;

export function mergeNearLevels(levels: readonly Level[], bars: readonly Bar[] | null, height: number, minPx = MERGE_PX): Level[] {
  const priced = levels.map((l) => ({ l, p: Number(l.price) })).filter((x) => Number.isFinite(x.p));
  if (priced.length < 2 || !bars?.length || height <= 0) return priced.map((x) => x.l);
  let lo = Infinity;
  let hi = -Infinity;
  for (const b of bars) {
    const h = Number(b.high);
    const w = Number(b.low);
    if (Number.isFinite(h)) hi = Math.max(hi, h);
    if (Number.isFinite(w)) lo = Math.min(lo, w);
  }
  for (const x of priced) {
    lo = Math.min(lo, x.p);
    hi = Math.max(hi, x.p);
  }
  if (!(hi > lo)) return priced.map((x) => x.l);
  const gap = ((hi - lo) * minPx) / height;
  priced.sort((a, b) => b.p - a.p);
  const out: Level[] = [];
  let group: { l: Level; p: number }[] = [];
  const flush = () => {
    if (!group.length) return;
    if (group.length === 1) {
      out.push(group[0].l);
    } else {
      const lead = [...group].sort((a, b) => WEIGHT.indexOf(a.l.tone) - WEIGHT.indexOf(b.l.tone))[0].l;
      const names = [...new Set(group.map((g) => g.l.label))];
      // 열쇠는 이긴 레벨이 앞(카드 강조 `slotOfLevel` 이 앞부분을 읽는다).
      const key = [lead.key, ...group.filter((g) => g.l !== lead).map((g) => g.l.key)].join('+');
      out.push({ ...lead, key, label: names.join(' · ') });
    }
    group = [];
  };
  for (const x of priced) {
    if (group.length && group[0].p - x.p > gap) flush();
    group.push(x);
  }
  flush();
  return out;
}
