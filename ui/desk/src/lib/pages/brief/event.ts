/**
 * 사건 4단 해석을 글줄로(순수 함수) — 원천 문장을 그대로 옮긴다(템플릿 문장·요약을 만들지 않음, D4).
 * 칸의 하위 모양이 원천마다 달라 알려진 원천 모양만 문장으로 꺼내고, 그 밖은 원문 JSON 한 줄.
 *   핵심 변화 = 공시 findings[].text · 인물 key_points `{point, topic}` → "topic — point" · 지분 사실 객체("키 값", null 값은 뺌)
 *   의미 = meaning.text
 *   방향·리스크 = direction_risk 의 stance · stance_evidence · confirmation(코드) + 사건 반응(reaction)의 반응 축
 *   "label_ko · +5분 p5% · +30분 p30%"(§15 — 변화율 %, 값이 없는 사유가 있으면 "· 갭 사유") · 관측 불가 사유(reaction.blank_reason).
 *   규칙이 만든 한국어 문장(구 confirmation_ko)은 서버가 싣지 않는다(§15).
 */
import { NO_REASON } from '../../blank';
import { kstHm, tradeDay } from '../../format';
import { say, term } from '../../glossary';
import type { EventInterpretation, EventReaction, KeyPoint, NewsLate, ReactionAxis } from '../../data/briefing';
import type { JsonObject } from '../../data/guard';
import { cellEntries } from '../../data/reason';
import { jsonText } from './view';

/**
 * 사건 시각 한 형식(초 없음 — 이벤트 표 · 브리핑 사건 줄 · 폰 줄이 같은 글자, 11-01 화면 검수: "09.23 11:20:00" · "2026-09-23" 이 한 표에 섞임):
 * 시각이 있으면 `11:20`(오늘) · `09.22 11:20`, 날짜만 있으면 `09.22`, 제출일만 있으면 `제출 09.22`, 셋 다 없으면 `시각 없음`.
 * `dateFirst` = 날짜를 먼저(인물 · 기관 발표 줄 — 날짜 단위로 읽는 행).
 */
export function eventWhen(e: { at: string | null; date: string | null; filed_date: string | null }, nowMs: number, dateFirst = false): string {
  if (dateFirst && e.date) return tradeDay(e.date);
  if (e.at) return kstHm(e.at, nowMs);
  if (e.date) return tradeDay(e.date);
  return e.filed_date ? `제출 ${tradeDay(e.filed_date)}` : '시각 없음';
}

export const STEP_LABELS = ['무엇', '핵심 변화', '의미', '방향·리스크'] as const;

export interface Step {
  label: (typeof STEP_LABELS)[number];
  /** 원문 줄(없으면 빈 목록 — 사유는 해석 전체의 blank_reason). */
  lines: string[];
}

function textIn(o: JsonObject, key: string): string | null {
  const v = Object.hasOwn(o, key) ? o[key] : null;
  return typeof v === 'string' && v.trim() !== '' ? v : null;
}

/** 핵심 변화 칸 → 원문 줄. */
export function changeLines(value: unknown): string[] {
  if (value === null || value === undefined) return [];
  if (Array.isArray(value)) {
    return value
      .map((item) => {
        if (typeof item === 'string') return item;
        if (item !== null && typeof item === 'object' && !Array.isArray(item)) {
          return textIn(item as JsonObject, 'text') ?? jsonText(item, 200);
        }
        return jsonText(item, 200);
      })
      .filter((line) => line !== '—');
  }
  if (typeof value === 'object') {
    // 사실 객체(지분) — 값이 null 인 항목은 사실이 아니라 빈 칸이라 줄로 옮기지 않는다. 아는 키는 사전 이름(2026-10-11 감사 —
    // shares_after 같은 원시 키 노출), 모르는 키는 원문 그대로. 숫자 문자열은 자릿수만 묶고 값은 바꾸지 않는다.
    return cellEntries(value as JsonObject)
      .filter(([, v]) => v !== null && v !== undefined)
      .map(([k, v]) => `${term('ownershipFact', k)?.known ? say('ownershipFact', k) : k} ${factValue(k, v)}`);
  }
  return [jsonText(value, 200)];
}

const DECIMAL_RE = /^-?\d+(\.\d+)?$/;

/** 지분 사실 값 한 칸 — 거래 코드는 사전 이름(원 코드 괄호), 숫자 문자열은 천 단위 묶음, 나머지는 원문. */
function factValue(key: string, v: unknown): string {
  if (key === 'transaction_codes' && typeof v === 'string') {
    return v
      .split('/')
      .map((c) => (term('secTxCode', c)?.known ? `${say('secTxCode', c)}(${c})` : c))
      .join(' · ');
  }
  if (typeof v === 'string' && DECIMAL_RE.test(v)) {
    const [whole, frac] = v.split('.');
    const sign = whole.startsWith('-') ? '−' : '';
    const digits = whole.replace('-', '').replace(/\B(?=(\d{3})+(?!\d))/g, ',');
    return `${sign}${digits}${frac !== undefined ? `.${frac}` : ''}`;
  }
  return jsonText(v, 80);
}

/** 의미 칸 → 원문 줄(문서·원문 요약 `text`). */
export function meaningLines(meaning: JsonObject | null): string[] {
  if (meaning === null) return [];
  const text = textIn(meaning, 'text');
  return text ? [text] : [];
}

/** 인물 요지(key_points) → "topic — point" 줄. */
export function keyPointLines(points: readonly KeyPoint[]): string[] {
  return points.map((k) => `${k.topic} — ${k.point}`);
}

const axisFmt = new Intl.NumberFormat('en-US', { maximumFractionDigits: 4 });

/** 반응 축 값 = 변화율(%, §15 — 소수 넷째 자리) · 부호 +/−. 봉이 없어 null 이면 "—". */
function axisValue(v: number | null): string {
  return v === null ? '—' : `${v > 0 ? '+' : v < 0 ? '−' : ''}${axisFmt.format(Math.abs(v))}%`;
}

/**
 * 반응 축 한 행 → "label_ko · +5분 p5% · +30분 p30%"(§15 — 이름이 없으면 축 코드) + 값이 없는 사유(`gap`)가 있으면 "· 갭 사유".
 * US2Y 는 수익률 방향 대리값(bp 아님)이라 축 근거(`basis`) 원문을 모달이 함께 보인다(EventModal).
 */
export function axisLine(a: ReactionAxis): string {
  const parts = [a.label_ko ?? a.axis, `+5분 ${axisValue(a.p5)}`, `+30분 ${axisValue(a.p30)}`];
  if (a.gap) parts.push(`갭 ${a.gap}`);
  return parts.join(' · ');
}

/** 반응 축 근거 한 줄 — "label_ko: basis" 를 잇는다(근거가 없는 축은 뺀다). 없으면 null. */
export function axisBasisLine(rows: readonly ReactionAxis[]): string | null {
  const parts = rows.filter((a) => a.basis).map((a) => `${a.label_ko ?? a.axis}: ${a.basis}`);
  // 저장 반응의 멈춘 원천(서버 문장) — 축마다 같으면 한 번만.
  const notes = [...new Set(rows.map((a) => a.source_note).filter((n): n is string => !!n))];
  parts.push(...notes);
  return parts.length ? parts.join(' · ') : null;
}

/**
 * 방향·리스크 칸 → 원문 줄(입장 · 근거 · 반응 확인 코드 · 반응 축 · 관측 불가 사유).
 * `reaction` = 사건의 반응(인물 reaction_reading — `confirmation` · `axis_rows` · `blank_reason`).
 */
export function directionLines(direction: JsonObject | null, reaction: EventReaction | null = null): string[] {
  const out: string[] = [];
  if (direction !== null) {
    // 공시·기사의 방향·리스크는 생산자가 라벨을 붙인 AI 설명(§24 — "AI 해석 — 매매 판단 아님")이다. 라벨을 먼저, 그대로.
    const label = textIn(direction, 'label');
    const explained = textIn(direction, 'basis') === 'AI_EXPLANATION';
    if (label) out.push(label);
    const stance = textIn(direction, 'stance');
    // 방향·어조가 생산자의 보정 분류일 때(§24 — "AI 분류 — 매매 판단 아님") = 그 라벨 + 서버가 준 확신도·기준 그대로.
    // 기준 미달이면 서버 값 "판단 보류", 분류기가 없었으면 서버 사유. 화면은 판정을 만들지 않는다.
    const stanceLabel = textIn(direction, 'stance_label');
    const conf = typeof direction.stance_confidence === 'number' ? direction.stance_confidence : null;
    const bar = typeof direction.stance_threshold === 'number' ? direction.stance_threshold : null;
    const noun = explained ? '방향' : stanceLabel ? '어조' : '입장';
    if (stanceLabel) {
      const measure = conf !== null ? ` (확신도 ${conf.toFixed(2)}${bar !== null ? ` · 기준 ${bar.toFixed(2)}` : ''})` : '';
      const why = textIn(direction, 'stance_reason');
      out.push(stance ? `${stanceLabel} · ${noun} ${say('stance', stance)}${measure}` : `${stanceLabel} · ${noun} 없음${why ? ` — ${why}` : ''}`);
    } else if (stance) {
      out.push(`${noun} ${say('stance', stance)}`);
    }
    const evidence = Object.hasOwn(direction, 'stance_evidence') ? direction.stance_evidence : null;
    if (evidence !== null && evidence !== undefined) {
      out.push(...(Array.isArray(evidence) ? evidence.map((e) => `근거 ${jsonText(e, 160)}`) : [`근거 ${jsonText(evidence, 160)}`]));
    }
    const risks = Object.hasOwn(direction, 'risks') ? direction.risks : null;
    if (Array.isArray(risks)) out.push(...risks.filter((r): r is string => typeof r === 'string' && r !== '').map((r) => `위험 ${r}`));
  }
  const confirmation = (direction ? textIn(direction, 'confirmation') : null) ?? reaction?.confirmation ?? null;
  // 판정 문구가 이미 "반응"을 담는 경우가 많아("긍정 반응 확인") 머리말은 "판정" — "반응 반응 관측 안 됨" 같은 겹말을 피한다.
  if (confirmation) out.push(`판정 ${say('confirmation', confirmation)}`);
  if (reaction !== null) {
    out.push(...reaction.axis_rows.map((a) => `반응 축 ${axisLine(a)}`));
    if (reaction.blank_reason) out.push(`반응 관측 불가 — ${reaction.blank_reason}`);
  }
  return out;
}

/** 원문 추출 사실 한 개(§24 — 생산자 필드 그대로). */
export interface FactLine {
  id: string;
  /** "라벨 · 원문 표기" (라벨이 없으면 원문 표기만). */
  text: string;
  /** 근거 위치(구획·블록) + 글자 범위. */
  where: string;
  /** 원문 인용(앞뒤 문맥 포함). */
  quote: string | null;
}

/** 원문 추출 사실 → 줄(값은 원문 표기 그대로 — 화면이 환산·계산하지 않는다). */
export function factLines(facts: readonly JsonObject[] | null | undefined): FactLine[] {
  if (facts === null || facts === undefined) return [];
  return facts.map((f, i) => {
    const label = textIn(f, 'label');
    const raw = textIn(f, 'text') ?? jsonText(Object.hasOwn(f, 'value') ? f.value : null, 80);
    const span = Array.isArray(f.span) && f.span.length === 2 ? ` · ${f.span[0]}–${f.span[1]}자` : '';
    return {
      id: textIn(f, 'fact_id') ?? String(i),
      text: label ? `${label} · ${raw}` : raw,
      where: `${textIn(f, 'locator') ?? `위치 — ${NO_REASON}`}${span}`,
      quote: textIn(f, 'quote'),
    };
  });
}

/** 4단(무엇 → 핵심 변화 → 의미 → 방향·리스크). 해석이 없으면(뉴스) 빈 목록. `reaction` = 사건의 반응(방향 칸에 수치로). */
export function steps(interp: EventInterpretation | null, reaction: EventReaction | null = null): Step[] {
  if (interp === null) return [];
  return [
    { label: '무엇', lines: interp.what ? [interp.what] : [] },
    { label: '핵심 변화', lines: interp.key_points ? keyPointLines(interp.key_points) : changeLines(interp.key_changes) },
    { label: '의미', lines: meaningLines(interp.meaning) },
    { label: '방향·리스크', lines: directionLines(interp.direction_risk, reaction) },
  ];
}

/** 피드 한 줄 — 무엇(제목) 뒤 세 칸의 첫 원문 줄을 잇는다. 셋 다 없으면 null(화면은 사유 원문). */
export function oneLine(interp: EventInterpretation | null, reaction: EventReaction | null = null): string | null {
  const said = steps(interp, reaction)
    .slice(1)
    .map((s) => s.lines[0])
    .filter((line): line is string => line !== undefined);
  return said.length ? said.join(' → ') : null;
}

/** 분 → "3일 2시간" · "5시간 10분" · "12분"(부호 없이). */
export function gapText(minutes: number): string {
  const m = Math.abs(Math.trunc(minutes));
  const d = Math.floor(m / 1440);
  const h = Math.floor((m % 1440) / 60);
  const r = m % 60;
  return d > 0 ? `${d}일 ${h}시간` : h > 0 ? `${h}시간 ${r}분` : `${r}분`;
}

const LAG_WORD = ['게시 세션', '전 세션', '2세션 전'] as const;

/**
 * ② 늦은 기사 표지 한 줄(서버 `late`, 규칙 news-late — 정민님 "어그로성·뒤늦은 기사"): 표지와 수치만, 좋고 나쁨은 말하지 않는다.
 * 툴팁 = 규칙 판과 읽은 세션마다 최대 움직임·ATR. 표지가 없으면 서버 사유, 칸 자체가 없으면(옛 서버·다른 표면) null.
 */
export function lateLine(late: NewsLate | null | undefined, why: string | null | undefined): { text: string; tip: string; late: boolean } | null {
  if (late === undefined) return null;
  if (late === null) return why ? { text: '가격 반응 표지 없음', tip: why, late: false } : null;
  const pct = (x: number | null) => (x === null ? '—' : `${x}%`);
  const tip = [
    `규칙 ${late.rule}`,
    ...late.sessions.map(
      (s) =>
        `${s.date}(${LAG_WORD[s.lag] ?? `${s.lag}세션 전`}) 최대 ${s.max_move_pct === null ? (s.max_move_pct_blank_reason ?? '—') : `${s.max_move_pct}%`} · ATR ${s.atr_pct === null ? (s.atr_pct_blank_reason ?? '—') : `${s.atr_pct}%`}${s.reacted ? ' · 반응' : ''}`,
    ),
  ].join('\n');
  const lag = late.lag_sessions === null ? '' : (LAG_WORD[late.lag_sessions] ?? `${late.lag_sessions}세션 전`);
  const move = `${pct(late.max_move_pct)} · ATR ${pct(late.atr_pct)}`;
  switch (late.mark) {
    case 'LATE_ARTICLE':
      return { text: `늦은 기사 — ${lag} 반응(${move}) ${late.gap_min === null ? '' : `${gapText(late.gap_min)} `}뒤 게시`, tip, late: true };
    case 'AHEAD_OF_REACTION':
      return { text: `반응 앞 기사 — 게시 ${late.gap_min === null ? '' : `${gapText(late.gap_min)} `}뒤 반응(${move})`, tip, late: false };
    default:
      return { text: '가격 반응 없음 — 읽은 세션의 최대 움직임이 ATR 문턱 미만', tip, late: false };
  }
}

