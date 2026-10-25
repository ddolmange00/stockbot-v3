/**
 * 시나리오 보드 한 줄(DESK-1018 §3.6 C7) — 서버 행(`ui.scenario_board.v1`)의 가격들을 한 축에 놓는 배치만. 가격·상태·거리는 서버 값 그대로,
 * 여기서 정하는 것은 위치(0–1)와 이름표뿐이다(조건 판정 · 등급 없음). 가격이 둘 미만이면 줄을 그리지 않는다(놓을 축이 없다).
 */
import type { BoardRow } from '../../data/scenarioBoard';
import { say } from '../../glossary';

export type MarkKind = 'h' | 'x' | 'e' | 'leg' | 'target' | 'mark' | 'guard' | 'tp';

export interface LineMark {
  key: string;
  kind: MarkKind;
  /** 짧은 이름표(선 위). */
  label: string;
  price: string;
  /** 0 = 축 왼쪽 끝(가장 낮은 가격), 1 = 오른쪽 끝. */
  pos: number;
  /** 툴팁 — 이름 전체와 서버 값. */
  tip: string;
}

export interface LineBand {
  key: 'support' | 'watch';
  label: string;
  from: number;
  to: number;
  tip: string;
}

export interface BoardLine {
  marks: LineMark[];
  bands: LineBand[];
}

/** 축 양 끝 여백(전체 폭의 비율) — 끝 가격의 이름표가 잘리지 않게. */
const PAD = 0.04;

function value(price: string | null): number | null {
  if (price === null) return null;
  const n = Number(price);
  return Number.isFinite(n) ? n : null;
}

/** 한 줄의 표지와 띠 — 낮은 가격이 왼쪽. */
export function boardLine(row: BoardRow, legWord: (kind: string) => string, statusWord: (status: string) => string): BoardLine | null {
  const raw: { key: string; kind: MarkKind; label: string; price: string | null; tip: string }[] = [];
  const lv = row.levels;
  // 이름표는 트레이더 말(정민님 10-26 — 코드 글자 E · X · H 대신 진입 · 무효 · 손절).
  raw.push({ key: 'h', kind: 'h', label: '손절', price: lv.h, tip: row.kind === 'LOT' ? '걸린 손절' : '손절선' });
  raw.push({ key: 'x', kind: 'x', label: '무효', price: lv.x, tip: '무효선(종가 판정)' });
  raw.push({ key: 'e', kind: 'e', label: row.kind === 'LOT' ? '평단' : '진입', price: lv.e, tip: row.kind === 'LOT' ? '평단' : '진입가' });
  if (row.kind === 'CANDIDATE') raw.push({ key: 'target', kind: 'target', label: '목표', price: lv.target, tip: '목표가' });
  if (row.kind === 'LOT') {
    row.legs.forEach((l, i) =>
      raw.push({ key: `leg${i}`, kind: 'leg', label: `${i + 1}`, price: l.price, tip: `${legWord(l.kind)} ${i + 1} · ${l.qty}주 · ${statusWord(l.status)}` }),
    );
    // FLOW-1018 §1-7: 절반 몫의 손절선(guard)과 TP1 · TP2 — 서버 값 그대로.
    if (row.tp1_guard) raw.push({ key: 'guard', kind: 'guard', label: '절반 손절', price: row.tp1_guard.line, tip: `절반 ${row.tp1_guard.qty}주의 손절선` });
    const tp = row.tp_lines;
    if (tp) {
      raw.push({ key: 'tp1', kind: 'tp', label: '1차 익절', price: tp.tp1, tip: `1차 익절${tp.tp1_basis ? `(${say('tpBasis', tp.tp1_basis, tp.tp1_basis)})` : ''}` });
      raw.push({ key: 'tp2', kind: 'tp', label: '2차 익절', price: tp.tp2, tip: `2차 익절 — 절반 몫의 익절${tp.tp2_basis ? `(${say('tpBasis', tp.tp2_basis, tp.tp2_basis)})` : ''}` });
    }
  }
  raw.push({ key: 'mark', kind: 'mark', label: '현재', price: row.current?.price ?? null, tip: '현재가(봇 기준가)' });
  const bandsRaw: { key: 'support' | 'watch'; label: string; lo: number; hi: number; tip: string }[] = [];
  if (row.kind === 'LOT' && row.zone) {
    for (const key of ['support', 'watch'] as const) {
      const b = row.zone[key];
      const lo = value(b?.lo ?? null);
      const hi = value(b?.hi ?? null);
      if (b && lo !== null && hi !== null) {
        bandsRaw.push({ key, label: key === 'support' ? '지지' : '저항', lo, hi, tip: `${key === 'support' ? '지지(마지막 돌파 띠)' : '지켜보는 띠'} ${b.lo}–${b.hi}` });
      }
    }
  }
  const known = raw.flatMap((m) => {
    const v = value(m.price);
    return v === null || m.price === null ? [] : [{ ...m, price: m.price, v }];
  });
  const all = [...known.map((m) => m.v), ...bandsRaw.flatMap((b) => [b.lo, b.hi])];
  const lo = Math.min(...all);
  const hi = Math.max(...all);
  if (all.length < 2 || !(hi > lo)) return null;
  const at = (v: number) => PAD + ((v - lo) / (hi - lo)) * (1 - 2 * PAD);
  return {
    marks: known.map((m) => ({ key: m.key, kind: m.kind, label: m.label, price: m.price, pos: at(m.v), tip: `${m.tip} ${m.price}` })),
    bands: bandsRaw.map((b) => ({ key: b.key, label: b.label, from: at(b.lo), to: at(b.hi), tip: b.tip })),
  };
}

/** 이름표 줄 — 가까운 표지(축 폭의 `gap` 안)는 위·아래로 번갈아 놓아 겹치지 않게. 0 = 위, 1 = 아래. */
export function labelRows(marks: readonly LineMark[], gap = 0.07): Map<string, 0 | 1> {
  const out = new Map<string, 0 | 1>();
  const sorted = [...marks].sort((a, b) => a.pos - b.pos);
  let lastPos = -1;
  let lastRow: 0 | 1 = 1;
  for (const m of sorted) {
    const row: 0 | 1 = m.pos - lastPos < gap ? (lastRow === 0 ? 1 : 0) : 0;
    out.set(m.key, row);
    lastPos = m.pos;
    lastRow = row;
  }
  return out;
}
