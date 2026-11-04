/**
 * 셋업 겹침(STR-31 §6 — 서버 `overlays.setups`, 일봉만) → 그릴 상자·선·피벗과 범례 글. 순수 함수 — 서버 점을 봉 번호로 옮길 뿐
 * 선을 다시 맞추거나 상태를 판정하지 않는다(상태·진입/무효/하드 손절·러너 일치는 서버 값).
 */
import { NO_REASON } from '../../blank';
import type { Bar } from '../../data/instrument';
import { pairOfKey, setupKey, type RunnerSource, type SetupBoxRole, type SetupItem, type SetupLineRole, type SetupOverlay, type SetupRunner, type SetupRunnerGate, type SetupState } from '../../data/setups';
import { kstStamp } from '../../format';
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
  /** 선 끝 이름표(E/X/H 와 피보나치 F — 나머지 선은 이름표 없이). */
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

/** 살아 있는 셋업 — 서버 상태가 대기(READY) · 진입(TRIGGERED)일 때만. 무효 · 만료 · 판정 못 함(null)은 살아 있지 않다. */
export function alive(item: Pick<SetupItem, 'state'>): boolean {
  return item.state === 'READY' || item.state === 'TRIGGERED';
}

/**
 * 흐리게 그릴 상태 — 살아 있지 않은 셋업(무효 · 만료 · 판정 못 함). 서버가 체결 뒤에도 손절선 닿음 · 무효선 아래 마감을 읽어 무효로 내린다
 * (chart-setups.2026-11-03.1, 정민님 11-03 INTC — 손절선 아래로 떨어진 셋업이 '진입' 선으로 남던 결함).
 */
export function faded(item: Pick<SetupItem, 'state'>): boolean {
  return !alive(item);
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

/** 러너 셋업 범위 `D1_SETUP_<셋업>_<T>` → 셋업 이름(용어집). 그 모양이 아니면 null(부르는 쪽이 원문을 툴팁에만). */
export function scopeName(scope: string | null): string | null {
  if (!scope) return null;
  const pair = pairOfKey(scope.replace(/^D1_SETUP_/, ''));
  return pair ? setupName(pair) : null;
}

/**
 * 셋업 가격 세 칸의 화면 말(정민님 10-26 — E · X · H 글자 대신 한국말). 서버 · 러너 계약의 E/X/H 는 그대로 두고 화면에서만 바꾼다.
 * 진입 = 진입선, 무효 = 종가로 깨지면 셋업이 끝나는 선, 손절 = 장중에 닿으면 바로 손절하는 선.
 */
export const LEVEL_WORD: Readonly<Record<'E' | 'X' | 'H', string>> = { E: '진입', X: '무효', H: '손절' };

// FIB = C7 의 되돌림 레벨(서버가 그린 0.5·0.786 — 비율 이름은 서버가 싣지 않아 화면도 붙이지 않음, 0.618 은 진입선).
const LINE_TAG: Partial<Record<SetupLineRole, string>> = { ENTRY: LEVEL_WORD.E, INVALIDATION: LEVEL_WORD.X, HARD_STOP: LEVEL_WORD.H, FIB: '되돌림' };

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

/**
 * 두 서버 값이 둘 다 있고 수로 다른가 — 검색식(lake scale 4)과 러너(틱 반올림)는 표기가 달라 글자로 견주지 않는다
 * (`263500` = `263500.0000`). 수로 못 읽으면 다르다고 말하지 않는다.
 */
export function differs(a: string | number | null, b: string | number | null): boolean {
  if (a === null || b === null) return false;
  const x = Number(a);
  const y = Number(b);
  return Number.isFinite(x) && Number.isFinite(y) && x !== y;
}

/** 러너 시나리오 가격 한 칸 — 검색식 값 곁에(값은 서버 문자열 그대로). */
export interface RunnerLevel {
  tag: 'E' | 'X' | 'H';
  runner: string | null;
  scan: string | number | null;
  differs: boolean;
  /** X 칸이 보유 로트의 X′(`held_x`)인가. */
  held?: boolean;
}

/**
 * O-24c: 보유 로트가 있는 후보의 러너 칸에 그 로트의 X′ 를 붙인다(보유 줄 `x` — 러너가 종가로 판정하는 선, 서버 값 그대로). 짝은 로트의
 * 시나리오 핀(`scenario_id` = `SCN:<후보 id>`)과 보유 중(`held`). 다른 항목 · 보유 없음은 그대로.
 */
export function withHeldX<T extends SetupOverlay | null>(
  overlay: T,
  positions: readonly { scenario_id: string; held: boolean | null; x: string | null }[],
): T {
  if (!overlay || !overlay.items) return overlay;
  const byScenario = new Map(positions.filter((p) => p.held && p.x !== null).map((p) => [p.scenario_id, p.x as string]));
  if (!byScenario.size) return overlay;
  return {
    ...overlay,
    items: overlay.items.map((it) => {
      const x = it.runner ? byScenario.get(`SCN:${it.runner.candidate_id}`) : undefined;
      return x && it.runner ? { ...it, runner: { ...it.runner, held_x: x } } : it;
    }),
  };
}

/** 러너 E/X/H 와 검색식 E/X/H 짝 — 러너 블록이 없으면 null. 셋 다 비면 빈 목록(까닭은 `levels_blank_reason`). */
export function runnerLevels(
  runner: SetupRunner | null,
  scan: { entry: string | number | null; invalidation: string | number | null; hard_stop: string | number | null },
): RunnerLevel[] | null {
  if (!runner) return null;
  const pairs = [
    ['E', runner.entry, scan.entry],
    ['X', runner.held_x ?? runner.invalidation, scan.invalidation],
    ['H', runner.hard_stop, scan.hard_stop],
  ] as const;
  if (pairs.every(([, r]) => r === null)) return [];
  const held = !!runner.held_x;
  return pairs.map(([tag, r, s]) => ({ tag, runner: r, scan: s, differs: differs(r, s), ...(tag === 'X' && held ? { held } : {}) }));
}

/** 러너 가격이 없는 까닭(용어집 말) — 가격이 있거나 러너 블록이 없으면 null. */
export function levelsBlankText(runner: SetupRunner | null): string | null {
  return runner?.levels_blank_reason ? say('runnerLevelsBlank', runner.levels_blank_reason, runner.levels_blank_reason) : null;
}

/** 러너 관문 한 마디(짧은 말 · 툴팁 문장) — 값은 서버 그대로, 사유 코드는 러너 원 코드의 용어집 말, `detail` 은 원문. */
export function gateNote(gate: SetupRunnerGate | null, blank: string | null): { short: string | null; tip: string | null } {
  if (!gate) return { short: null, tip: blank ? `러너 관문 — ${blank}` : null };
  const status = say('runnerGateStatus', gate.status, gate.status);
  // 제외 = 러너 관문 사유 코드, 셋업 사실 품질 미달로 건너뜀 = 그 사실의 품질(DEGRADED …).
  const why =
    gate.status === 'EXCLUDED' && gate.code
      ? say('runnerObsCode', gate.code, gate.code)
      : gate.status === 'NOT_JUDGED' && gate.not_judged === 'SETUPS_NOT_HEALTHY'
        ? `셋업 사실 품질 ${gate.code ? say('dataQuality', gate.code, gate.code) : '미달'}`
        : null;
  const notJudged = gate.status === 'NOT_JUDGED' && gate.not_judged ? say('runnerGateNotJudged', gate.not_judged, gate.not_judged) : null;
  const tip = [
    why ? `${status} — ${why}` : status,
    gate.detail ? `러너 원문: ${gate.detail}` : null,
    notJudged,
    gate.session ? `세션 ${gate.session}${gate.runner_session && gate.runner_session !== gate.session ? ` · 러너 최신 세션 ${gate.runner_session}` : ''}` : null,
    gate.strategy ? `전략 ${gate.strategy}` : null,
    gate.observed_at ? `관측 ${gate.observed_at}` : null,
  ].filter((p): p is string => p !== null);
  return { short: why ? `${status} · ${why}` : status, tip: tip.join('\n') };
}

/** 러너 연결 한 마디 — 러너가 이 셋업으로 연 후보가 있으면 그 상태, 러너 가격이 검색식과 다르면 그 칸(러너 값 · 검색식 값). */
export function runnerNote(item: SetupItem): string | null {
  const r = item.runner;
  if (!r) return null;
  const state = r.entry_state ? say('entryState', r.entry_state, r.entry_state) : r.candidate_state ? say('candidateState', r.candidate_state, r.candidate_state) : `상태 — ${NO_REASON}`;
  const mismatch = r.chart_matches_runner === false ? ' · 차트 값이 봇 셋업 값과 다름' : '';
  const diff = (runnerLevels(r, item) ?? [])
    .filter((l) => l.differs)
    .map((l) => ` · 러너 ${LEVEL_WORD[l.tag]}${l.held ? ' X′(보유 로트 · 종가 판정선)' : ''} ${numberText(Number(l.runner))}(검색식 ${numberText(Number(l.scan))})`)
    .join('');
  const blank = levelsBlankText(r);
  return `러너 보유 후보 · ${state}${mismatch}${diff}${blank ? ` · ${blank}` : ''}`;
}

/**
 * 마지막 봉을 판정하지 못한 원인 한 줄(`last_unjudged` = `<종류>:<봉>/<필요>`, 02 C1-1) — "마지막 봉 판정 못 함 — 이력 봉 부족 30/60봉".
 * 형식이 다르면 원문 그대로, 판정했으면(null) null. 판정·원인은 서버 값.
 */
export function unjudgedText(code: string | null | undefined): string | null {
  if (!code) return null;
  const m = /^([A-Z0-9_]+):(\d+)\/(\d+)$/.exec(code);
  if (!m) return `마지막 봉 판정 못 함 — ${code}`;
  return `마지막 봉 판정 못 함 — ${say('setupEligibilityShort', m[1], m[1])} ${m[2]}/${m[3]}봉`;
}

/** 러너 적격 표지의 첫째(서버 우선순위) — 적격이거나 표지가 없으면 null(화면이 적격으로 채우지 않는다). */
export function excludedBy(eligibility: readonly string[] | null | undefined): string | null {
  const first = eligibility?.[0] ?? null;
  return first && first !== 'ELIGIBLE' ? first : null;
}

/**
 * 첫째 표지의 말 — 러너 관문 제외면 러너 사유 코드까지(`러너 관문 제외 · 지정 종목`), 그 밖은 용어집 그대로.
 * 적격이거나 표지가 없으면 null. `domain` = 문장(범례) 또는 짧은 말(표 칸·칩).
 */
export function excludedLabel(
  eligibility: readonly string[] | null | undefined,
  gate: SetupRunnerGate | null,
  domain: 'setupEligibility' | 'setupEligibilityShort',
): string | null {
  const ex = excludedBy(eligibility);
  if (!ex) return null;
  if (ex === 'RUNNER_GATE_EXCLUDED' && gate?.status === 'EXCLUDED') return gateNote(gate, null).short;
  return say(domain, ex, ex);
}

/** 표지 전부를 문장으로(툴팁) — 판정 못 한 관문의 사유, 러너 관문 결과(원문·세션·관측) 포함. 아무것도 없으면 null. */
export function eligibilityText(
  eligibility: readonly string[] | null | undefined,
  blank: string | null | undefined,
  gate: SetupRunnerGate | null = null,
  gateBlank: string | null = null,
): string | null {
  const gateTip = gate ? gateNote(gate, null).tip : gateBlank && gateBlank !== blank ? gateNote(null, gateBlank).tip : null;
  const parts = [
    ...(eligibility ?? []).filter((c) => !(gate && (c === 'RUNNER_GATE_EXCLUDED' || c === 'ELIGIBLE'))).map((c) => say('setupEligibility', c, c)),
    ...(blank ? [`판정 불가 — ${blank}`] : []),
    ...(gateTip ? [gateTip] : []),
  ];
  return parts.length ? parts.join('\n') : null;
}

/** 범례 한 줄 — 이름·(러너 적격 표지의 첫째)·상태·진입/무효/손절·형성 시점·러너 연결(값은 서버). */
export function setupLegend(item: SetupItem): string {
  const excluded = excludedLabel(item.eligibility, item.runner_gate, 'setupEligibility');
  const parts = [setupName(item), ...(excluded ? [excluded] : []), stateTip(item)];
  const lv = [
    item.entry !== null ? `${LEVEL_WORD.E} ${numberText(item.entry)}` : null,
    item.invalidation !== null ? `${LEVEL_WORD.X} ${numberText(item.invalidation)}` : null,
    item.hard_stop !== null ? `${LEVEL_WORD.H} ${numberText(item.hard_stop)}` : null,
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

// ─────────────────────────────── 오른쪽 패널의 셋업 목록(정민님 10-19) ───────────────────────────────

/** 상태 짧은 말 — 정민님 10-19 화면 용어(대기 · 진입 · 무효 · 만료). 서버 상태 코드는 곁에 그대로. */
export const SETUP_STATE_SHORT: Readonly<Record<SetupState, string>> = { READY: '대기', TRIGGERED: '진입', INVALIDATED: '무효', EXPIRED: '만료' };

/** 상태 짧은 말 — 서버가 상태를 판정하지 못했으면(null — 판정 뒤 단절) '판정 불가'(대기로 채우지 않는다). */
export function stateShort(item: Pick<SetupItem, 'state'>): string {
  return item.state === null ? '판정 불가' : (SETUP_STATE_SHORT[item.state] ?? item.state);
}

/**
 * 끝났거나 판정 못 한 셋업의 날짜 · 까닭 한 마디(서버 `state_at` · `state_cause`) — `10-30 손절선 닿음` · `11-02 무효선 아래 마감` ·
 * `10-28 체결 없이 셋업 끝남`, 판정 못 함 = `10-30부터 판정 뒤 가격 기준 단절`(까닭 코드가 없으면 서버 사유 첫 마디). 살아 있으면 null.
 */
export function endedNote(item: Pick<SetupItem, 'state' | 'state_at' | 'state_cause' | 'state_blank_reason'>): string | null {
  if (alive(item)) return null;
  const at = item.state_at ? md(item.state_at) : null;
  const cause = item.state_cause ? say('setupCause', item.state_cause, item.state_cause) : null;
  if (item.state === null) {
    const why = cause ?? (item.state_blank_reason ? item.state_blank_reason.split(' — ')[0] : NO_REASON);
    return `${at ? `${at}부터 ` : ''}${why}`;
  }
  return [at, cause].filter((x): x is string => x !== null).join(' ') || null;
}

/**
 * 상태 한 줄(차트 아이콘 팝업 · 셋업 시트 카드) — 살아 있으면 `대기` · `진입 10-30`(체결 봉), 끝났으면 `무효 10-30 · 손절선 닿음` ·
 * `만료 10-28`, 판정 못 함은 `판정 불가 · 10-30부터 판정 뒤 가격 기준 단절`. 모두 서버 값의 말.
 */
export function stateLine(item: Pick<SetupItem, 'state' | 'state_at' | 'state_cause' | 'state_blank_reason'>): string {
  const short = stateShort(item);
  if (item.state === 'READY') return short;
  if (item.state === 'TRIGGERED' || item.state === 'EXPIRED') return `${short}${item.state_at ? ` ${md(item.state_at)}` : ''}`;
  const note = endedNote(item);
  if (item.state === null) return `${short}${note ? ` · ${note}` : ''}`;
  const cause = item.state_cause ? say('setupCause', item.state_cause, item.state_cause) : null;
  return `${short}${item.state_at ? ` ${md(item.state_at)}` : ''}${cause ? ` · ${cause}` : ''}`;
}

/** 상태 툴팁 — 상태 정의(용어집) + 끝난 날짜 · 까닭, 판정 못 했으면 서버 사유 전문. */
export function stateTip(item: Pick<SetupItem, 'state' | 'state_at' | 'state_cause' | 'state_blank_reason'>): string {
  if (item.state === null) return `판정 불가 — ${item.state_blank_reason ?? NO_REASON}`;
  const note = endedNote(item);
  return `${say('setupState', item.state, item.state)}${note ? ` · ${note}` : ''}`;
}

/** 형성 시점 한 마디 — 서버 `bars_since_formed`(봉 수), 없으면 `formed_at`(봉 이름표), 둘 다 없으면 null. */
export function setupAge(item: Pick<SetupItem, 'bars_since_formed' | 'formed_at' | 'start_clipped'>): string | null {
  if (item.bars_since_formed !== null) return item.bars_since_formed === 0 ? '마지막 봉에 형성' : `형성 ${item.bars_since_formed}봉 전`;
  if (item.formed_at) return `형성 ${item.formed_at}${item.start_clipped ? '(시작은 창 밖)' : ''}`;
  return null;
}

/**
 * 오른쪽 패널 · 차트가 처음 고를 셋업 — 서버 순서의 첫 살아 있는 셋업(대기 · 진입). 살아 있는 셋업이 없으면 null — 끝난 셋업을 기본으로
 * 골라 그 선을 차트에 그리지 않는다(정민님 11-03 INTC: 끝난 셋업의 선이 오른쪽 끝까지 살아 있는 것처럼 그려짐). 지난 셋업은 사용자가 고를 때만.
 * 순서는 서버 그대로(다시 매기지 않는다).
 */
export function defaultSetupKey(items: readonly SetupItem[] | null | undefined): string | null {
  const first = items?.find(alive);
  return first ? itemKey(first) : null;
}

/**
 * 셋업 줄의 봇 칸(`봇 <상태> · <사유>`, 정민님 10-19) — 러너 연결(`runner`)이 있으면 러너의 진입 · 후보 상태(용어집), 없으면 러너 기록을
 * 읽었을 때만(`runner_source.status = READY`) '자동매매 대상 아님' + 서버 적격 표지 첫째, 못 읽었으면 그 사유. 화면은 상태를 만들지 않는다.
 * (정민님 10-26 — '봇 안 봄 · 후보 모양 아님' 대신 트레이더가 읽는 말.)
 */
export interface SetupBotCell {
  text: string;
  /** 러너가 이 셋업으로 후보를 열었는가(강조색). */
  on: boolean;
  tip: string | null;
}

/** 봇 칸의 까닭 — 용어집 짧은 말이 트레이더에게 뜻이 안 닿는 표지만 여기서(서버 문장은 툴팁 그대로). */
const BOT_WHY: Readonly<Record<string, string>> = {
  // 러너는 '대기 · 진입선 가까이 · 관찰 전용 아님' 인 셋업만 후보로 연다(STR-31 §1, 레지스트리 NOT_CANDIDATE_SHAPED).
  NOT_CANDIDATE_SHAPED: '진입선 근처 대기 셋업 아님',
};

export function setupBotCell(item: SetupItem, source: RunnerSource | null): SetupBotCell {
  const r = item.runner;
  if (r) {
    const state = r.entry_state ? say('entryState', r.entry_state, r.entry_state) : r.candidate_state ? say('candidateState', r.candidate_state, r.candidate_state) : NO_REASON;
    // 정민님 10-20: 줄마다 '봇 관찰 · 러너 시나리오 전 — 러너 가격 아직 없음'은 길고 놀란다 — 가격이 빈 까닭(레지스트리 문장)은 툴팁
    // (`runnerNote` 가 이미 싣는다). 차트 값과 러너 값이 다르다는 사실만 글자에 남긴다(차트가 그리는 값을 의심해야 하므로).
    const mismatch = r.chart_matches_runner === false ? ' · 차트 값이 러너 값과 다름' : '';
    return { text: `봇 ${state}${mismatch}`, on: true, tip: runnerNote(item) };
  }
  if (source === null) return { text: '봇 연결 칸 없음', on: false, tip: `이 서버는 자동매매 연결 정보를 보내지 않음 — ${NO_REASON}` };
  if (source.status !== 'READY') return { text: '러너 기록 못 읽음', on: false, tip: source.blank_reason ?? say('runtimeSource', source.status, source.status) };
  const first = excludedBy(item.eligibility);
  const ex = (first && BOT_WHY[first]) ?? excludedLabel(item.eligibility, item.runner_gate, 'setupEligibilityShort');
  return { text: `자동매매 대상 아님${ex ? ` · ${ex}` : ''}`, on: false, tip: eligibilityText(item.eligibility, item.eligibility_blank_reason, item.runner_gate, item.runner_gate_blank_reason) };
}

/** `YYYY-MM-DD` → `MM-DD`(다른 모양은 그대로). */
const md = (d: string) => (/^\d{4}-\d{2}-\d{2}/.test(d) ? d.slice(5, 10) : d);

/** 뺀 봉 코드의 짧은 말(서버 `excluded_tail.code`) — 서버 문장 전체는 툴팁. 모르는 코드는 코드 그대로. */
const TAIL_SHORT: Readonly<Record<string, string>> = { REGULAR_VOLUME_UNKNOWN: '정규장 거래량 확정 뒤' };

/**
 * 셋업 머리 줄 — `10-16 종가까지 판정 · 10-19 봉은 정규장 거래량 확정 뒤`(서버 `judged_through` · `excluded_tail`). 뺀 봉의 날짜 = 받은
 * 일봉 중 판정한 날 뒤의 봉(서버 봉 이름표). 판정 못 한 원인(`last_unjudged`)이 있으면 그 말. 아무것도 없으면 null. `tip` = 서버 문장.
 */
export function setupHeadLine(ov: SetupOverlay | null | undefined, bars: readonly Bar[]): { text: string; tip: string | null } | null {
  if (!ov) return null;
  const parts: string[] = [];
  const through = ov.judged_through;
  if (through) parts.push(`${md(through)} 종가까지 판정`);
  const tail = ov.excluded_tail;
  if (tail) {
    const after = through ? bars.filter((b) => !b.time && b.date > through).map((b) => md(b.date)) : [];
    const which = after.length ? `${after.join(' · ')} 봉은` : `맨 뒤 ${tail.bars ?? '—'}봉은`;
    parts.push(`${which} ${TAIL_SHORT[tail.code] ?? tail.code}`);
  }
  const unjudged = unjudgedText(ov.last_unjudged);
  if (unjudged) parts.push(unjudged);
  // FIX-1025 E12: 셋업은 장전에 한 번 판정한 것 — 장중에는 다시 판정하지 않는다.
  if (ov.prepared_at) parts.push(`판정 ${kstStamp(ov.prepared_at)}`);
  return parts.length ? { text: parts.join(' · '), tip: tail?.text ?? null } : null;
}
