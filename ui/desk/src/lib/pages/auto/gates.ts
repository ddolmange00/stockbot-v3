/**
 * 러너 게이트 미리보기 지금(정합 5, `ui.runtime_gates.v1`)의 화면 말 — 서버 판정(게이트 번호 · §15 사유 · 조건 코드 · 크기 숫자)을
 * 사전 말로 옮길 뿐, 다시 판정하지 않는다. 배수 ppm → ×배수, 10진 문자열의 자리 묶기만 한다.
 */
import { describeError, type FetchError } from '../../data/protocol';
import type { GateItem, GatesData } from '../../data/runtimeGates';
import { say } from '../../glossary';
import { NO_REASON } from '../../blank';
import { decimalText, type Tone } from './view';

/** 조건 원문의 앞 코드(서버 `codes` 의 셋째 자리 — `GATE_<n>;<사유>;<조건 코드>`) — 없으면 null. */
export function conditionCode(item: GateItem): string | null {
  return item.verdict === 'REFUSED' ? (item.codes[2] ?? null) : null;
}

/** ppm → `×0.85`(소수 둘째 자리). */
export function multText(ppm: number | string | null): string {
  if (ppm === null) return '—';
  const n = typeof ppm === 'number' ? ppm : Number(ppm);
  return Number.isFinite(n) ? `×${(n / 1_000_000).toFixed(2)}` : String(ppm);
}

/** 판정 한 줄(표 칸 · 서랍 머리): 막힘 = 게이트 · 사유 · 조건 말 / 통과 = N주(중재 전) / 미리보기 안 됨 = 까닭. */
export function gateShort(item: GateItem): string {
  switch (item.verdict) {
    case 'REFUSED': {
      const gate = item.gate ? say('gateNumber', item.gate, `게이트 ${item.gate}`) : `게이트 번호 — ${NO_REASON}`;
      const parts = [gate, item.reason ? say('noTrade', item.reason, item.reason) : null];
      const code = conditionCode(item);
      if (code && code !== item.reason) parts.push(say('gateCondition', code, code));
      return parts.filter(Boolean).join(' · ');
    }
    case 'PASS':
      return item.sized?.qty !== null && item.sized?.qty !== undefined ? `통과 · ${item.sized.qty}주(중재 전)` : '통과(중재 전)';
    case 'NOT_PREVIEWED': {
      const code = item.not_previewed?.code ?? null;
      return `미리보기 안 됨 · ${code ? say('gateNotPreviewed', code, code) : '까닭 없음'}`;
    }
    default:
      return item.codes.length ? item.codes.join(' · ') : '판정 코드 없음';
  }
}

export function gateTone(item: GateItem): Tone {
  return item.verdict === 'REFUSED' ? 'warn' : item.verdict === 'PASS' ? 'ok' : 'muted';
}

/** 통과한 요청의 크기 줄(서버 숫자 그대로 — 자리 묶기·배수 표기만). */
export function sizedLines(item: GateItem): string[] {
  const s = item.sized;
  if (!s) return [];
  const num = (v: string | null) => (v === null ? '—' : decimalText(v));
  const out = [
    `수량 ${s.qty ?? '—'}주 · 지정가 ${num(s.limit)}${s.ladder_tranches !== null ? ` · 사다리 ${s.ladder_tranches}단(첫 단)` : ''}`,
    `1R 예산 ${num(s.budget_1r)} · 최종 배수 ${multText(s.final_mult_ppm)}`,
  ];
  if (s.axes_ppm.length) out.push(`축 ${s.axes_ppm.map((a) => `${a.axis} ${multText(a.ppm)}`).join(' · ')}`);
  out.push(`요청 자본 ${num(s.requested)}(수수료 예비 ${num(s.fee_budget)} 포함) · 노출 ${num(s.exposure)} · 손절 시 손실 ${num(s.loss)}`);
  out.push(s.adv_cap_qty !== null ? `거래대금(ADV) 상한 ${s.adv_cap_qty}주` : '거래대금(ADV) 없음 — 자르지 않음');
  if (s.unobserved.length) out.push(`관측 없이 통과한 게이트 ${s.unobserved.join(' · ')}`);
  if (s.sector) out.push(`집중 구간 ${s.sector}`);
  return out;
}

/** 설명 줄(서버 글자): 조건·까닭 원문, 크기, 판정이 적힌 시각, 초안을 만든 대기 판단 시각. */
export function gateLines(item: GateItem, stamp: (at: string) => string): string[] {
  const out: string[] = [];
  if (item.verdict === 'REFUSED') {
    if (item.condition) out.push(`계획기 원문 — ${item.condition}`);
    if (item.quality) out.push(`읽은 데이터 품질 ${say('dataQuality', item.quality, item.quality)}`);
  }
  if (item.verdict === 'NOT_PREVIEWED' && item.not_previewed) out.push(`원문 — ${item.not_previewed.why}`);
  out.push(...sizedLines(item));
  out.push(`판정 기록 ${item.at ? stamp(item.at) : '시각 없음'}${item.source_decided_at ? ` · 대기 판단 ${stamp(item.source_decided_at)}` : ''}`);
  return out;
}

/** 표 칸 하나(후보 하나): 판정 있으면 그 말, 없으면 "—" 와 까닭(판정 없음은 판정 없음으로). */
export interface GateCell {
  text: string;
  tone: Tone;
  tip: string | null;
}

export function gateCell(data: GatesData | null, error: FetchError | null, candidateId: string, stamp: (at: string) => string): GateCell {
  if (error) return { text: '판독 실패', tone: 'muted', tip: `러너 게이트 미리보기를 읽지 못함 — ${describeError(error)}` };
  if (!data) return { text: '—', tone: 'muted', tip: '러너 게이트 미리보기 읽는 중' };
  if (!data.preview) return { text: '—', tone: 'muted', tip: data.blank_reason ?? '러너 게이트 미리보기 기준 기록 없음' };
  const item = data.preview.items.find((i) => i.candidate_id === candidateId) ?? null;
  if (!item) {
    return {
      text: '—',
      tone: 'muted',
      tip: '러너 미리보기에 이 후보가 없음 — 마지막 미리보기 뒤에 대기에 들었거나 기본(모의) 계좌 시장 밖',
    };
  }
  return { text: gateShort(item), tone: gateTone(item), tip: gateLines(item, stamp).join('\n') };
}

/** 미리보기 머리 한 줄: 기준·마지막 기록 시각과 박자. */
export function previewMeta(data: GatesData, stamp: (at: string) => string): string {
  const p = data.preview;
  if (!p) return data.blank_reason ?? '러너 게이트 미리보기 기준 기록 없음';
  const parts = [
    p.written_at ? `마지막 기록 ${stamp(p.written_at)}` : null,
    p.every_s !== null ? `${p.every_s}초마다 판정 · 바뀐 것만 기록` : null,
    p.refresh_s !== null ? `통과 수치 ${Math.round(p.refresh_s / 60)}분마다 갱신` : null,
  ];
  return parts.filter(Boolean).join(' · ');
}
