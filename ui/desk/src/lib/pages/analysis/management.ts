/**
 * 보유 로트의 관리 칸(FLOW-1018 §1-7 '프로필', 러너 `ManageMemory::profile_facts` — 서버 `management`)을 한 줄씩: 관리 프로필(단타 · 스윙 ·
 * 미정) · 강한 저항대 판단(지켜보는 띠 · 마지막 판정과 그 확인) · 단타 급등 · 장중 과열 봉 · 재매수 대기. 서버 값과 용어집 말만 쓴다 —
 * 판정 · 점수를 만들지 않는다(정민님 10-18 익절·관리 = 셋업 × 종목 등급).
 */
import type { BandJudged, Management } from '../../data/runtime';
import { headClause } from '../../blank';
import { kstStamp } from '../../format';
import { say } from '../../glossary';
import { decimalText } from '../auto/view';

export interface ManagementLine {
  label: string;
  text: string;
  /** 근거(툴팁) — 없으면 null. */
  tip: string | null;
  /** 값이 없어 사유만 있는 줄. */
  blank: boolean;
}

const when = (iso: string | null): string | null => (iso ? kstStamp(iso) : null);
const join = (parts: readonly (string | null | false | undefined)[]): string => parts.filter(Boolean).join(' · ');

/** CVD 를 못 쓴 까닭(러너 코드 쉼표 이음, `CODE:원문` 꼴 포함) → 말. 모르는 코드는 그대로. */
export function bandWhyText(why: string): string {
  return why
    .split(',')
    .map((part) => {
      const [code, detail] = part.split(/:(.*)/s);
      const word = say('bandWhy', code, code);
      return detail ? `${word}(${detail})` : word;
    })
    .join(' · ');
}

/** 마지막으로 견준 봉 한 줄: 판정 · 판단 봉 · 종가 · 확인 근거와 그 값. */
export function bandJudgedText(l: BandJudged): { text: string; tip: string } {
  const confirm =
    l.basis === 'CVD'
      ? `CVD ${l.cvd_delta !== null ? l.cvd_delta.toLocaleString('ko-KR') : '—'}`
      : l.basis
        ? `${l.volume.toLocaleString('ko-KR')}${l.volume_mean !== null ? ` / 기준 ${l.volume_mean.toLocaleString('ko-KR')}` : ''}`
        : null;
  return {
    text: join([
      say('bandVerdict', l.verdict, l.verdict),
      `${say('barTf', l.tf, l.tf)} 종가 ${decimalText(l.close)}`,
      confirm && `확인 = ${say('bandBasis', l.basis, '—')} ${confirm}`,
    ]),
    tip: join([
      `띠 ${decimalText(l.lo)}–${decimalText(l.hi)}`,
      when(l.bar_end) && `봉 끝 ${when(l.bar_end)}`,
      l.why && `CVD 로 확인하지 못한 까닭: ${bandWhyText(l.why)}`,
    ]),
  };
}

/** 관리 칸 전체 → 줄들. 프로필 · 저항대는 늘(없으면 사유), 급등 · 과열 · 재매수는 있을 때만. */
export function managementLines(m: Management): ManagementLine[] {
  const out: ManagementLine[] = [];
  const p = m.profile;
  if (p) {
    const head = p.undecided ? '미정 — 스윙 규칙으로 관리(첫 등급이 한 번 정함)' : say('tradeProfile', p.profile, p.profile);
    const grade = p.grade ? `등급 ${p.grade}` : `등급 없음${p.grade_cause ? `(${say('storyCause', p.grade_cause, p.grade_cause)})` : ''}`;
    out.push({
      label: '관리 프로필',
      text: join([head, say('setupFamily', p.family, p.family), grade]),
      tip: join([
        p.story_ppm !== null && `스토리 점수 ${(p.story_ppm / 10_000).toFixed(1)}%`,
        p.story_session && `스토리 회차 ${p.story_session}`,
        `정한 때 ${say('profileSource', p.source, p.source)}${when(p.set_at) ? ` ${when(p.set_at)}` : ''}`,
        when(p.decided_at) && `첫 등급으로 정함 ${when(p.decided_at)}`,
        when(p.promoted_at) && `단타 → 스윙 승격 ${when(p.promoted_at)}`,
        p.legs_due && '안 나간 사다리 다리를 거둘 차례(단타로 정해짐)',
      ]) || null,
      blank: false,
    });
  } else {
    // 사유는 머리말만 글자로(문장 전체는 툴팁 — "관리 프로필 없음 — 첫 판단 봉 전이거나 …" 2026-11-02 화면 점검).
    const h = headClause(m.profile_blank_reason ?? '—');
    out.push({ label: '관리 프로필', text: h.head, tip: h.tip, blank: true });
  }
  const b = m.band;
  if (b) {
    const state = [
      b.reject_due && '거부 확인 — 전량 익절 진행 중',
      b.half_due && '애매 — 절반 익절 진행 중',
      b.half_taken && '애매 절반 익절 마침',
      b.breakout_floor && `돌파 — 손절 ${decimalText(b.breakout_floor)}`,
    ];
    const last = b.last ? bandJudgedText(b.last) : null;
    const watch = b.watch
      ? `지켜보는 띠 ${decimalText(b.watch.lo)}–${decimalText(b.watch.hi)}(${say('barTf', b.watch.tf, b.watch.tf)} · 강도 ${(b.watch.strength_milli / 1000).toFixed(2)}${b.watch.judged ? ` · 판단 봉 ${b.watch.judged}` : ''})`
      : null;
    out.push({
      label: '강한 저항대',
      text: join([watch, last && `마지막 판정 ${last.text}`, ...state]) || '판단 기록만 있고 지켜보는 띠 없음',
      tip: join([
        last?.tip,
        b.watch?.id && `띠 id ${b.watch.id}`,
        when(b.watch?.touched_end ?? null) && `처음 닿은 봉 끝 ${when(b.watch?.touched_end ?? null)}`,
        b.passed.length > 0 && `돌파한 띠 ${b.passed.length}개(하단 ${b.passed.map(decimalText).join(', ')}) — 다시 저항으로 보지 않음`,
      ]) || null,
      blank: false,
    });
  } else {
    const h = headClause(m.band_blank_reason ?? '—');
    out.push({ label: '강한 저항대', text: h.head, tip: h.tip, blank: true });
  }
  const s = m.day_surge;
  if (s) {
    out.push({
      label: '단타 급등',
      text: join([`종가 ${decimalText(s.close)}(전일 ${decimalText(s.prior_close)})`, s.part_taken ? '3분의 1 익절 마침' : '본절 뒤 3분의 1 익절 대기']),
      tip: join([when(s.at) && `급등 ${when(s.at)}`, `일봉 ATR ${decimalText(s.atr)}`, s.base && `기준가 ${decimalText(s.base)}`]) || null,
      blank: false,
    });
  }
  const c = m.day_climax;
  if (c) {
    out.push({
      label: '장중 과열 봉',
      text: `손절을 그 봉 저점 ${decimalText(c.low)} 로 · 거래량 ${c.volume.toLocaleString('ko-KR')} / 기준 ${c.expected.toLocaleString('ko-KR')}`,
      tip: join([when(c.bar_end) && `봉 끝 ${when(c.bar_end)}`, `기준 = ${say('bandBasis', c.basis, c.basis)}`, `15분봉 ATR ${decimalText(c.atr)}`]) || null,
      blank: false,
    });
  }
  const r = m.rebuy;
  if (r) {
    const support = r.support_lo && r.support_hi ? `지지 ${decimalText(r.support_lo)}–${decimalText(r.support_hi)}${r.support_source ? `(${say('rebuySupport', r.support_source, r.support_source)})` : ''}` : '지지 못 찾음';
    out.push({
      label: '재매수 대기',
      text: join([`${r.until_day} 까지`, `익절 ${decimalText(r.exit_price)}(${r.exit_day}) 아래`, support]),
      tip: join([
        r.floor && `일봉 종가가 ${decimalText(r.floor)} 아래면 대기 끝`,
        `등급 ${r.grade}`,
        `거부한 띠 ${decimalText(r.band_lo)}–${decimalText(r.band_hi)}`,
        when(r.armed_at) && `건 때 ${when(r.armed_at)}`,
      ]) || null,
      blank: false,
    });
  }
  return out;
}
