/**
 * 자동매매 국장·미장(§5.2 Z1–Z8) · 계좌 · 시스템의 화면 계산 — 표시 형식과 배치만 만든다(plan/UI.md §16).
 * 값·판정은 만들지 않는다: 상태·사유·건수는 서버 값 그대로, 없는 값은 서버가 선언한 계약 공백(`gaps`)으로만 말한다.
 * 여기서 하는 계산은 셋뿐이다 — 10진 문자열의 자릿수 표기, 받은 시각과 지금의 차이(남은 시간·경과), 가격 사다리 눈금의 위치(배치).
 */
import { kstStamp } from '../../format';
import { say } from '../../glossary';
import { NO_REASON, reasonText } from '../../blank';
import { systemWords } from '../system/words';
import type { Gap, Lanes, PositionRow, RuntimeControl, RuntimeMarket, RuntimeSource } from '../../data/runtime';
import { bpText, type DistanceBlock, type LevelDistance, type MarkBlock } from '../../data/valuation';

export type Tone = 'ok' | 'warn' | 'crit' | 'muted';

/**
 * 수량이 0 인 열린 로트 — 진입 주문이 걸려 있고 아직 체결이 없다(검수 G-07: 러너는 CLOSED 아닌 로트를 모두 보유 목록에 싣고,
 * 그때 평단 칸은 진입 지정가다). 서버 값(10진 문자열)이 0 인지만 본다 — 판정이 아니라 사실. 서버의 '실보유' 필드는 계약 공백.
 */
export function zeroQty(qty: string): boolean {
  return /^-?0+(\.0+)?$/.test(qty);
}

/** 보유 여부의 재료 — 서버 `held`·`not_held_reason`(ec eb0a278fa), 옛 서버면 수량만. */
export interface HeldFacts {
  qty: string;
  held?: boolean | null;
  not_held_reason?: string | null;
}

/** 실보유가 아닌 열린 로트 — 서버 `held = false`, 서버가 그 칸을 내지 않으면(옛 서버) 수량 0. */
export function notHeld(r: HeldFacts): boolean {
  return r.held === false || ((r.held === null || r.held === undefined) && zeroQty(r.qty));
}

/** 실보유 아닌 행의 짧은 말(서버 문장의 앞 마디)과 툴팁 문장 — 서버 문장이 없으면(옛 서버) 수량 0 사실만. */
export function notHeldNote(r: HeldFacts): { short: string; tip: string } {
  const reason = r.not_held_reason ?? null;
  return reason ? { short: reason.split(' — ')[0], tip: reason } : { short: '진입 주문 대기', tip: '수량 0 인 열린 로트 — 진입 주문이 걸려 있고 체결 없음(옛 서버: 서버 사유 칸 없음)' };
}

/**
 * 오늘 체결 수 글자(서버 `today.fills`) — 체결이 있는 쪽만("매수 3 · 매도 34", "매도 34"), 하나도 없으면 "없음"
 * (정민님 10-28 "매수 0 매도 0 이딴 게" — 0 건을 매수 0 · 매도 0 으로 늘어놓지 않는다). 값은 서버 그대로.
 */
export function fillsTodayText(fills: { buy: number; sell: number }): string {
  if (fills.buy === 0 && fills.sell === 0) return '없음';
  const parts = [fills.buy ? `매수 ${fills.buy.toLocaleString('ko-KR')}` : null, fills.sell ? `매도 ${fills.sell.toLocaleString('ko-KR')}` : null];
  return parts.filter(Boolean).join(' · ');
}

/** 보유 칸 글자 — 실보유 로트 수와 진입 대기 로트 수를 따로. 목록이 null 이면 '—'. */
export function heldCount(rows: readonly HeldFacts[] | null): string {
  if (rows === null) return '—';
  const pending = rows.filter(notHeld).length;
  return `${rows.length - pending}${pending ? ` · 진입 대기 로트 ${pending}` : ''}`;
}

/**
 * §15 보유 행의 시나리오 칸 — 서버의 지금 개정(`scenario_revision_now`: 존 기계 기록 또는 진입 핀)과 진입 때 개정이 다르면 둘 다.
 * 옛 서버(칸 없음)는 진입 핀의 개정만.
 */
export function scenarioCell(r: Pick<PositionRow, 'scenario_id' | 'scenario_revision' | 'scenario_revision_now' | 'scenario_revision_now_basis' | 'scenario_revision_now_blank_reason'>): { text: string; tip: string } {
  const pin = r.scenario_revision;
  const nowRev = r.scenario_revision_now;
  if (nowRev === null) {
    const why = r.scenario_revision_now_blank_reason;
    return { text: `${r.scenario_id} · 개정 ${pin}`, tip: why ? `지금 개정 — ${why}` : '진입 때 개정(옛 서버 — 지금 개정 칸 없음)' };
  }
  const basis = r.scenario_revision_now_basis === 'ZONE_MACHINE' ? '존 기계 기록' : '진입 핀(존 기계 기록 전)';
  return nowRev === pin
    ? { text: `${r.scenario_id} · 개정 ${nowRev}`, tip: `지금 개정 = 진입 때 개정 · 근거 ${basis}` }
    : { text: `${r.scenario_id} · 개정 ${nowRev}(진입 ${pin})`, tip: `지금 개정 ${nowRev} · 진입 때 ${pin} · 근거 ${basis}` };
}

/** 존 띠 한 줄 "1,000–1,020" — 서버 10진 문자열 그대로(자릿수 묶음만). */
export function bandText(b: { lo: string; hi: string }): string {
  return `${decimalText(b.lo)}–${decimalText(b.hi)}`;
}

/**
 * §15 손절 상향 사유 한 줄(요청형 모델만 — 포트폴리오 · P-03): 사유 코드의 화면 말 + 존 기계 상향이면 존 띠·개정. 상향 기록이 없으면
 * 서버 사유(툴팁)와 짧은 말, 칸 자체가 없으면(자동매매 Z5 · 옛 서버) null.
 */
export function raiseCell(r: Pick<PositionRow, 'last_raise' | 'last_raise_blank_reason' | 'zone'>): { text: string; tip: string } | null {
  const raise = r.last_raise;
  if (raise === null) {
    const why = r.last_raise_blank_reason;
    return why ? { text: '상향 기록 없음', tip: why } : null;
  }
  const word = say('tapeCategory', raise.code, raise.code);
  const z = raise.zone;
  const zone = z && z.lo !== null && z.hi !== null ? ` · 존 ${bandText({ lo: z.lo, hi: z.hi })}${z.rev !== null ? `(개정 ${z.rev})` : ''}` : '';
  const id = r.zone?.last?.id ?? r.zone?.support?.id ?? null;
  const at = raise.decided_at ? kstStamp(raise.decided_at) : null;
  const tip = [
    `사유 코드 ${raise.code}`,
    raise.level !== null ? `제안 가격 ${decimalText(raise.level)}(호가 정렬 전)` : raise.level_blank_reason,
    z?.x ? `새 X ${decimalText(z.x)}` : null,
    z && z.m5_close_over_hi !== null ? `돌파 때 M5 종가 ${z.m5_close_over_hi ? '띠 위' : '띠 위 아님'}(기록만)` : null,
    zone && id ? `띠 id ${id}` : null,
    at ? `결정 ${at}` : null,
  ]
    .filter(Boolean)
    .join(' · ');
  return { text: `${word}${zone}`, tip };
}

/**
 * §15 존 기계 한 줄(자동매매 Z5 · P-03): "존 개정 2 · 지지 1,000–1,020 · 익절 대기" + 툴팁(지금 X·H, 지켜보는 띠와 닿았는지,
 * 요청한 불타기, 되돌림 확인, 기록만 한 사건, 보유 중 개정 링크). 한 줄에는 봇이 지금 기다리는 것(띠 닿기)을 보인다 — 띠 거부는 기록만(T1.7 9b6949167, 존 익절 없음)
 * (리드 08 2026-10-14 — 서버 값 그대로). 기록이 없으면 null(사유는 `zone_blank_reason` — 부르는 쪽이 필요하면 보인다).
 */
export function zoneCell(r: Pick<PositionRow, 'zone'>): { text: string; tip: string } | null {
  const z = r.zone;
  if (z === null) return null;
  const support = z.support ? ` · 지지 ${bandText(z.support)}` : '';
  const tip = [
    `존 기계 개정 ${z.rev}`,
    z.x !== null ? `지금 X ${decimalText(z.x)}` : null,
    z.h !== null ? `계획 H ${decimalText(z.h)}(걸린 손절은 행의 손절)` : null,
    z.support ? `지지(마지막 돌파 띠) ${bandText(z.support)}${z.support.id ? ` · id ${z.support.id}` : ''}` : z.support_blank_reason,
    z.watch ? `지켜보는 띠 ${bandText(z.watch)}` : z.watch_blank_reason,
    z.watch && z.touched !== null ? (z.touched ? '지켜보는 띠에 닿음 — 거부 판정 가능' : '지켜보는 띠에 아직 안 닿음 — 거부는 닿은 뒤에만 판정') : null,
    z.pending_add ? say('zoneAdd', z.pending_add, z.pending_add) : null,
    z.retested ? '돌파 띠 되돌림 확인됨' : null,
    z.noted ? `기록만 한 사건: ${say('zoneNoted', z.noted, z.noted)}` : null,
    z.revision_link ? `보유 중 개정 링크 ${z.revision_link}` : z.revision_link_blank_reason,
  ]
    .filter(Boolean)
    .join(' · ');
  return { text: `존 개정 ${z.rev}${support}${zoneWaiting(z)}`, tip };
}

/**
 * TP1 칸(FLOW-1018 §1-7) — guard 가 걸렸으면 절반의 손절선 · 수량, 아니면 TP1 · TP2 선. 서버 값 그대로, 상태 말은 용어집.
 * 둘 다 없으면 null(행의 사유는 툴팁이 아니라 P-03 에서).
 */
export function tpCell(r: Pick<PositionRow, 'tp1_guard' | 'tp_lines'>): { text: string; tip: string } | null {
  const g = r.tp1_guard;
  const tp = r.tp_lines;
  if (g === null && tp === null) return null;
  const tip = [
    tp ? say('judgeState', `pm.tp1.${tp.state}`, tp.state) : null,
    g ? `TP1 guard — 절반 ${decimalText(g.qty)}주의 손절선 ${decimalText(g.line)}` : null,
    g ? (g.order !== null ? `보호 매도 ${g.order}` : g.order_blank_reason) : null,
    tp ? (tp.tp1 !== null ? `TP1 ${decimalText(tp.tp1)}${tp.tp1_basis ? `(${say('tpBasis', tp.tp1_basis, tp.tp1_basis)})` : ''}` : tp.why.tp1 ?? null) : null,
    tp ? (tp.tp2 !== null ? `TP2 ${decimalText(tp.tp2)}${tp.tp2_basis ? `(${say('tpBasis', tp.tp2_basis, tp.tp2_basis)})` : ''} — 그림만(닿아도 팔지 않음 · 강한 저항대 판단의 대상)` : tp.why.tp2 ?? null) : null,
    tp?.covers_lot ? '보유가 guard 수량 이하 — guard 선이 남은 전부의 손절' : null,
  ]
    .filter(Boolean)
    .join(' · ');
  if (g) return { text: `guard ${decimalText(g.line)} · ${decimalText(g.qty)}주`, tip };
  return { text: tp && tp.tp1 !== null ? `TP1 ${decimalText(tp.tp1)}` : say('judgeState', `pm.tp1.${tp?.state ?? ''}`, 'TP1 선 없음'), tip };
}

/** 존 기계가 지금 기다리는 것(서버 값만): 지켜보는 띠에 닿음(거부 판정 가능 — 거부는 기록만). 없으면 빈 글자. */
function zoneWaiting(z: NonNullable<PositionRow['zone']>): string {
  if (z.watch && z.touched) return ' · 띠 닿음';
  return '';
}

/**
 * 서버 10진 문자열 → 자릿수 구분 글자. 소수 표기(2026-10-11 대표님 승인 표시 자릿수 · 10-26 "92.3500 → 92.35"): 끝의 0 은 둘째 자리까지만
 * 남기고(값은 같다), 1 이상인 수의 셋째 자리 이하가 0 이 아니면 둘째 자리로 반올림해 보인다. 1 미만은 그대로(값 자체가 작은 단위).
 */
export function decimalText(value: string): string {
  const negative = value.startsWith('-');
  const body = negative ? value.slice(1) : value;
  let [whole, fraction] = body.split('.') as [string, string | undefined];
  if (fraction !== undefined && fraction.length > 2) {
    const trimmed = fraction.replace(/0+$/, '');
    if (trimmed.length <= 2) fraction = trimmed === '' ? undefined : trimmed.padEnd(2, '0');
    else if (/^[1-9]\d*$/.test(whole) && Number.isFinite(Number(body))) [whole, fraction] = Number(body).toFixed(2).split('.') as [string, string];
    else fraction = trimmed;
  }
  const grouped = whole.replace(/\B(?=(\d{3})+(?!\d))/g, ',');
  return `${negative ? '−' : ''}${grouped}${fraction !== undefined ? `.${fraction}` : ''}`;
}

/** 금액 + 통화(국장 원 · 미장 USD). 통화는 계좌 행의 값이다 — 시장으로 추정하지 않는다. */
export function moneyText(value: string, currency: string | null): string {
  const unit = currency === 'KRW' ? '원' : currency ?? '';
  return unit === '원' ? `${decimalText(value)}원` : `${decimalText(value)}${unit ? ` ${unit}` : ''}`;
}

/** 부호 방향(10진 문자열) — 한국 관례 색(상승 빨강 · 하락 파랑)을 고르는 데만 쓴다. */
export function decimalDirection(value: string | null): 'up' | 'down' | 'flat' | null {
  if (value === null) return null;
  if (/^-/.test(value) && /[1-9]/.test(value)) return 'down';
  if (/[1-9]/.test(value)) return 'up';
  return 'flat';
}

/** 공통 머리(`runtime_source`) 한 줄 — 서버 상태 그대로(READY = 청록 · NOT_READY = 호박 · NOT_CONFIGURED = 흐림). */
export function sourceLine(src: RuntimeSource): { tone: Tone; text: string; tip: string } {
  const gens = src.deployments
    .map((d) => `runtime 세대 ${d.runtime.generation ?? '—'}/${d.runtime.expected_generation} · execution 세대 ${d.execution.generation ?? '—'}/${d.execution.expected_generation}`)
    .join(' · ');
  const status = say('runtimeSource', src.status, src.status);
  const tone: Tone = src.status === 'READY' ? 'ok' : src.status === 'NOT_READY' ? 'warn' : 'muted';
  const text = src.blank_reason ? `${status} — ${src.blank_reason}` : status;
  return { tone, text, tip: [`원천 러너 기록`, gens || '배포 없음', src.as_of_blank_reason].filter(Boolean).join(' · ') };
}

/**
 * 러너 원천이 준비되지 않아 빈 구획의 짧은 말(2026-10-11 D1) — 페이지 맨 위 원천 줄이 사유 전문을 한 번 말하므로 구획은 이것만.
 * 원천이 준비됐으면 null(그 구획만의 사유를 전문으로).
 */
export function absentShort(src: RuntimeSource): string | null {
  return src.status === 'READY' ? null : `러너 ${say('runtimeSource', src.status, src.status)}`;
}

/** 노선도 역(Z3) — 서버가 준 순서 그대로, 이름만 사전으로. 종결 레인은 건수만(목록은 P-04 페이지). */
export interface Station {
  key: string;
  label: string;
  code: string;
  count: number;
  terminal: boolean;
}

export function stations(lanes: Lanes): Station[] {
  const open = lanes.open.map((l) => ({
    key: l.entry_state ? `${l.state}:${l.entry_state}` : l.state,
    label: l.entry_state ? say('entryState', l.entry_state, l.entry_state) : say('candidateState', l.state, l.state),
    code: l.entry_state ? `${l.state} · ${l.entry_state}` : l.state,
    count: l.count,
    terminal: false,
  }));
  const closed = lanes.closed.map((l) => ({
    key: `CLOSED:${l.terminal_reason}`,
    label: say('terminal', l.terminal_reason, l.terminal_reason),
    code: `CLOSED · ${l.terminal_reason}`,
    count: l.count,
    terminal: true,
  }));
  return [...open, ...closed];
}

/** 만료까지 남은 시간(받은 만료 시각 − 지금). 지난 만료는 "만료 시각 지남" — 판정은 러너가 한다(종결 레인으로 옮김). */
export function untilText(iso: string | null, now: number): string {
  if (iso === null) return '—';
  const ms = Date.parse(iso) - now;
  if (ms <= 0) return '만료 시각 지남';
  const min = Math.floor(ms / 60_000);
  if (min < 60) return `${min}분 남음`;
  const hr = Math.floor(min / 60);
  if (hr < 48) return `${hr}시간 ${min % 60}분 남음`;
  return `${Math.floor(hr / 24)}일 ${hr % 24}시간 남음`;
}

/** 서버가 선언한 계약 공백 하나(없으면 null — 화면이 공백을 지어내지 않는다). */
export function gapOf(gaps: readonly Gap[], field: string): Gap | null {
  return gaps.find((g) => g.field === field) ?? null;
}

/**
 * 가격 사다리 눈금(Z5) — 러너 포지션이 가진 가격(최초 손절 · 현재 손절 · 평단 · 기준가)만 한 줄 위에 놓는다. 위치는 그 가격들의
 * 최소·최대 사이의 비율(배치일 뿐 값이 아니다). 가격이 하나뿐이면 가운데. "본전 보호" 같은 이름표는 러너가 게시하지 않으므로
 * 붙이지 않는다(눈금 위치로만 보인다).
 */
export interface LadderMark {
  key: 'initial_stop' | 'stop' | 'avg' | 'mark';
  label: string;
  value: string;
  pos: number;
}

function asNumber(s: string): number {
  return Number(s);
}

export function ladder(p: PositionRow): LadderMark[] {
  const raw: { key: LadderMark['key']; label: string; value: string | null }[] = [
    { key: 'initial_stop', label: '최초 손절', value: p.initial_stop },
    { key: 'stop', label: '손절', value: p.stop },
    { key: 'avg', label: '평단', value: p.avg_price },
    { key: 'mark', label: '기준가', value: p.mark },
  ];
  const known = raw.filter((r): r is { key: LadderMark['key']; label: string; value: string } => r.value !== null);
  const values = known.map((r) => asNumber(r.value));
  const lo = Math.min(...values);
  const hi = Math.max(...values);
  return known.map((r) => ({
    key: r.key,
    label: r.label,
    value: r.value,
    pos: hi === lo ? 0.5 : (asNumber(r.value) - lo) / (hi - lo),
  }));
}

/** Z1 의 시장 몫(KILL · 진입 정지) — 러너 제어 기록 그대로. 기록이 없으면 서버가 "제어 기록 없음"을 사유로 준다. */
export function controlLine(control: RuntimeControl | null, reason: string | null): { tone: Tone; text: string; tip: string | null } {
  if (control === null) return { tone: 'muted', text: '진입 제어 확인 불가', tip: reason ? reasonText(reason) : null };
  // 러너가 판독하지 못하는 제어 기록 = 러너는 킬이 켜진 것으로 취급(서버 state · 사유 그대로).
  if (control.state === 'UNREADABLE') return { tone: 'crit', text: '진입 제어 확인 불가 · 신규 진입 막힘', tip: control.blank_reason };
  if (control.kill.engaged === true) {
    // 사유 문장 안 개발 이름(operator:dashboard 등)은 말로 — 원문 · 작동 주체는 툴팁.
    const why = control.kill.reason ? systemWords(control.kill.reason) : null;
    const tip = [why?.raw ? `원문 ${why.raw}` : null, control.kill.actor ? `작동 주체 ${control.kill.actor}` : null].filter(Boolean).join(' · ') || null;
    return { tone: 'crit', text: `긴급정지 작동${why ? ` — ${why.text}` : ''}`, tip };
  }
  if (control.paused === true) return { tone: 'warn', text: '신규 진입 정지(보유 관리는 계속)', tip: control.blank_reason };
  if (control.kill.engaged === null || control.paused === null) return { tone: 'muted', text: '진입 제어 일부 확인 불가', tip: control.blank_reason ? reasonText(control.blank_reason) : null };
  return { tone: 'ok', text: '긴급정지 해제 · 신규 진입 가능', tip: control.blank_reason };
}

export const MARKET_WORD: Record<RuntimeMarket, string> = { KR: '국장', US: '미장' };

/**
 * 러너 기준가 한 칸(세대 10 표시 평가) — 값은 서버 문자열 그대로, 낡음·원천·as-of 는 서버 판정 그대로 툴팁으로.
 * 기준가가 없으면 서버 사유를 툴팁에 두고 칸은 "—".
 */
/** 러너 기준가의 시각이 무엇의 시각인지(2026-10-08 대표님 결정 — REST 호가 신선도는 조회 시각, 기준가는 사건 시각 그대로). */
const MARK_TIME: Record<string, string> = { LIVE_QUOTE: '시세 시각', KIS_SWEEP: '스윕 수신 시각', BROKER_ROW: '잔고 응답 시각', BOOK_MID: '호가 사건 시각', TRADE: '체결 시각', D1_CLOSE: '일봉' };

/** 수집기 시세가 정규장 밖 세션(주간거래 · 프리마켓 · 애프터마켓)의 체결가일 때 그 세션 말 — 아니면 null(2026-10-28). */
export function extendedSession(mark: MarkBlock | null): string | null {
  if (mark?.source !== 'LIVE_QUOTE' || mark.session === null || !['DAY', 'PRE', 'AFTER'].includes(mark.session)) return null;
  return say('priceSession', mark.session, mark.session);
}

/** 기준가 원천 말 — 정규장 밖 수집기 시세는 "주간 거래 체결가 (BAQ)"처럼 세션과 거래소를 적는다. */
function markSourceText(mark: MarkBlock): string {
  const session = extendedSession(mark);
  if (session !== null) return `${session} 체결가${mark.venue ? ` (${mark.venue})` : ''}`;
  return say('markSource', mark.source, mark.source ?? (mark.blank_reason ? '원천 값 없음' : `원천 — ${NO_REASON}`));
}

export function markCell(mark: MarkBlock | null, nowMs: number): { text: string; stale: boolean; tip: string | null } {
  if (mark === null) return { text: '—', stale: false, tip: '이 조회 모델에는 러너 기준가가 없음(세대 10 이전 러너)' };
  if (mark.price === null) return { text: '—', stale: false, tip: mark.blank_reason };
  const timeWord = extendedSession(mark) !== null ? '체결 시각' : (MARK_TIME[mark.source ?? ''] ?? '기준');
  const parts = [
    `${markSourceText(mark)}${mark.as_of ? ` · ${timeWord} ${kstStamp(mark.as_of, nowMs)}` : ''}`,
    mark.age_sec !== null ? `그 시각부터 ${mark.age_sec}초` : null,
    mark.blank_reason,
  ].filter(Boolean);
  return { text: decimalText(mark.price), stale: mark.status === 'STALE', tip: parts.join(' · ') };
}

/** 진입(또는 손절·목표)까지 러너가 잰 거리 — `bp` 를 퍼센트 글자로 옮길 뿐(값은 서버 bp). */
export function distanceCell(level: LevelDistance | null, block: DistanceBlock | null): { text: string; tip: string | null } {
  if (block === null) return { text: '—', tip: '이 조회 모델에는 러너 거리가 없음(세대 10 이전 러너)' };
  if (level === null || level.distance_bp === null) return { text: '—', tip: block.blank_reason };
  return { text: bpText(level.distance_bp) ?? '—', tip: `수준 ${decimalText(level.price)} − 기준가 = ${level.distance ? decimalText(level.distance) : '—'}${block.blank_reason ? ` · ${block.blank_reason}` : ''}` };
}

/** 도넛 조각(배치 — 서버 bp 를 호 길이로). 조각 사이 틈 1.5° · 0 인 칸은 그리지 않는다. */
export function donutArcs(parts: { key: string; share_bp: number | null }[]): { key: string; d: string }[] {
  const R = 42;
  const out: { key: string; d: string }[] = [];
  let start = -90;
  for (const p of parts) {
    const bp = p.share_bp ?? 0;
    if (bp <= 0) continue;
    const sweep = (bp / 10_000) * 360;
    const a0 = ((start + 0.75) * Math.PI) / 180;
    const a1 = ((start + Math.max(sweep - 0.75, 0.76)) * Math.PI) / 180;
    const large = sweep > 180 ? 1 : 0;
    out.push({ key: p.key, d: `M ${50 + R * Math.cos(a0)} ${50 + R * Math.sin(a0)} A ${R} ${R} 0 ${large} 1 ${50 + R * Math.cos(a1)} ${50 + R * Math.sin(a1)}` });
    start += sweep;
  }
  return out;
}
