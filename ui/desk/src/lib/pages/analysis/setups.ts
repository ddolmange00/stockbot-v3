/**
 * 셋업 겹침(STR-31 §6 — 서버 `overlays.setups`, 일봉만) → 그릴 상자·선·피벗과 범례 글. 순수 함수 — 서버 점을 봉 번호로 옮길 뿐
 * 선을 다시 맞추거나 상태를 판정하지 않는다(상태·진입/무효/하드 손절·러너 일치는 서버 값).
 */
import type { Bar } from '../../data/instrument';
import { setupKey, type SetupBoxRole, type SetupItem, type SetupLineRole, type SetupOverlay } from '../../data/setups';
import { say } from '../../glossary';
import { numberText } from './view';

/** 그릴 상자 — 봉 번호 구간·가격 구간. */
export interface SetupBoxDraw {
  item: SetupItem;
  role: SetupBoxRole;
  from: number;
  to: number;
  lo: number;
  hi: number;
}

/** 그릴 선 — 두 점(봉 번호·값)과 오른쪽 끝까지 이어 그릴지. */
export interface SetupLineDraw {
  item: SetupItem;
  role: SetupLineRole;
  from: { index: number; level: number };
  to: { index: number; level: number };
  extend: boolean;
  /** 선 끝 이름표(E/X/H 만 — 나머지 선은 이름표 없이). */
  label: string | null;
}

/** 피벗 — 봉 번호와 서버 이름표(코드 → 용어집 말). */
export interface SetupPivotDraw {
  item: SetupItem;
  index: number;
  price: number;
  label: string;
}

export interface SetupDraws {
  boxes: SetupBoxDraw[];
  lines: SetupLineDraw[];
  pivots: SetupPivotDraw[];
}

/** 흐리게 그릴 상태 — 무효·만료(지나간 셋업). */
export function faded(item: SetupItem): boolean {
  return item.state === 'INVALIDATED' || item.state === 'EXPIRED';
}

/** 셋업 검색에서 고른 셋업인가(`focus` = `setupKey`, 없으면 null). */
export function focused(item: Pick<SetupItem, 'setup' | 'timing'>, focus: string | null): boolean {
  return focus !== null && itemKey(item) === focus;
}

/** 흐리게 그릴지 — 지나간 셋업이거나, 셋업 검색에서 고른 셋업이 있을 때 그 밖의 셋업. */
export function dimmed(item: SetupItem, focus: string | null): boolean {
  return faded(item) || (focus !== null && !focused(item, focus));
}

/** 고른 셋업이 이 차트 겹침에 있는가 — 없으면 강조하지 않는다(다른 셋업을 흐리게만 만들지 않게). */
export function focusIn(ov: SetupOverlay | null | undefined, focus: string | null): boolean {
  return focus !== null && !!ov?.items?.some((item) => focused(item, focus));
}

function barIndex(bars: readonly Bar[]): Map<string, number> {
  return new Map(bars.map((b, i) => [b.time ? `${b.date} ${b.time}` : b.date, i]));
}

/** 셋업 이름 — `셋업 이름(타이밍 문장)`. 코드는 용어집 말로(말줄임 없음). */
export function setupName(item: Pick<SetupItem, 'setup' | 'timing'>): string {
  return `${say('setup', item.setup, item.setup)}(${say('setupTiming', item.timing, item.timing)})`;
}

const LINE_TAG: Partial<Record<SetupLineRole, string>> = { ENTRY: 'E', INVALIDATION: 'X', HARD_STOP: 'H' };

/** 보이는 봉 안에 양 끝이 있는 선·상자·피벗만 — 창 밖으로 잘린 것은 그리지 않는다(서버 `start_clipped` 는 범례가 말한다). */
export function setupDraws(ov: SetupOverlay | null | undefined, bars: readonly Bar[]): SetupDraws {
  const out: SetupDraws = { boxes: [], lines: [], pivots: [] };
  if (!ov?.items || bars.length === 0) return out;
  const index = barIndex(bars);
  const at = (label: string | null) => (label === null ? undefined : index.get(label));
  for (const item of ov.items) {
    for (const b of item.boxes) {
      const from = at(b.from_at);
      const to = at(b.to_at);
      if (from === undefined || to === undefined || b.lo === null || b.hi === null) continue;
      out.boxes.push({ item, role: b.role, from, to, lo: Math.min(b.lo, b.hi), hi: Math.max(b.lo, b.hi) });
    }
    for (const l of item.lines) {
      const from = at(l.from.at);
      const to = at(l.to.at);
      if (from === undefined || to === undefined || l.from.level === null || l.to.level === null) continue;
      const tag = LINE_TAG[l.role];
      out.lines.push({
        item,
        role: l.role,
        from: { index: from, level: l.from.level },
        to: { index: to, level: l.to.level },
        extend: l.extend,
        label: tag ? `${tag} ${numberText(l.to.level)}` : null,
      });
    }
    for (const p of item.pivots) {
      const i = at(p.at);
      if (i === undefined || p.price === null) continue;
      out.pivots.push({ item, index: i, price: p.price, label: p.label ? say('setupPivot', p.label, p.label) : '' });
    }
  }
  return out;
}

/** 러너 연결 한 마디 — 러너가 이 셋업으로 연 후보가 있으면 그 상태, 차트 값이 러너 시나리오와 다르면 그렇다고. */
export function runnerNote(item: SetupItem): string | null {
  const r = item.runner;
  if (!r) return null;
  const state = r.entry_state ? say('entryState', r.entry_state, r.entry_state) : r.candidate_state ? say('candidateState', r.candidate_state, r.candidate_state) : '상태 미상';
  const mismatch = r.chart_matches_runner === false ? ' · 차트 값이 러너 시나리오와 다름' : '';
  return `러너 보유 후보 · ${state}${mismatch}`;
}

/** 러너 적격 표지의 첫째(서버 우선순위) — 적격이거나 표지가 없으면 null(화면이 적격으로 채우지 않는다). */
export function excludedBy(eligibility: readonly string[] | null | undefined): string | null {
  const first = eligibility?.[0] ?? null;
  return first && first !== 'ELIGIBLE' ? first : null;
}

/** 표지 전부를 문장으로(툴팁) — 판정 못 한 관문의 사유 포함. 아무것도 없으면 null. */
export function eligibilityText(eligibility: readonly string[] | null | undefined, blank: string | null | undefined): string | null {
  const parts = [...(eligibility ?? []).map((c) => say('setupEligibility', c, c)), ...(blank ? [`판정 불가 — ${blank}`] : [])];
  return parts.length ? parts.join('\n') : null;
}

/** 범례 한 줄 — 이름·(러너 적격 표지의 첫째)·상태·E/X/H·형성 시점·러너 연결(값은 서버). */
export function setupLegend(item: SetupItem): string {
  const excluded = excludedBy(item.eligibility);
  const parts = [setupName(item), ...(excluded ? [say('setupEligibility', excluded, excluded)] : []), say('setupState', item.state, item.state)];
  const lv = [
    item.entry !== null ? `E ${numberText(item.entry)}` : null,
    item.invalidation !== null ? `X ${numberText(item.invalidation)}` : null,
    item.hard_stop !== null ? `H ${numberText(item.hard_stop)}` : null,
  ].filter(Boolean);
  if (lv.length) parts.push(lv.join(' '));
  if (item.entry_dist_atr !== null) parts.push(`진입선까지 ${numberText(item.entry_dist_atr)} ATR`);
  if (item.formed_at) parts.push(`형성 ${item.formed_at}${item.start_clipped ? '(시작은 창 밖)' : ''}`);
  const runner = runnerNote(item);
  if (runner) parts.push(runner);
  return parts.join(' · ');
}

/** 차트·검색 공통 키 — 행에서 차트로 넘어갈 때 강조할 셋업. */
export function itemKey(item: Pick<SetupItem, 'setup' | 'timing'>): string {
  return setupKey(item.setup, item.timing);
}
