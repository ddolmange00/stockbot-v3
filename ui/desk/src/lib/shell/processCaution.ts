/**
 * 프로세스 램프(FIX-1025 E1) — 상단 바 마스터 경보 · 주의 목록에 올릴 프로세스 사실. 원천 = `ui.runtime_health.v1` 의 감독기 줄
 * (`supervisors[]` — stockctl 단계 · 실패 · 맡은 자식 목록)과 자식 줄(`services[]` — 감독기가 적은 running · health_stale · fault ·
 * restarts, 상태 파일 status) · 러너 맥박(`heartbeats[]` status). 판정은 전부 서버 값이다: 기준(초 · 횟수)을 화면이 정하지 않는다.
 * 글은 한국어만 — 서비스 id · 실패 원문(영어) · 경로는 보이지 않는다(FIX-1025 E13). 2026-10-23 시세 수집기가 재시작 한도에 닿아 멈춘
 * 것을 데스크가 이틀 동안 보이지 않았다(W7 §1).
 */
import { kstStamp } from '../format';
import { say } from '../glossary';
import type { RuntimeHealthData, ServiceRow } from '../data/runtime';
import type { CautionItem } from './caution.svelte';

/** 자식 id → 화면 이름. 모르는 id 는 "프로세스". */
const SERVICE_NAME: Readonly<Record<string, string>> = {
  STOCK_RUNTIME: '러너',
  STOCK_EXECD: '집행기',
  STOCK_EXECD_LIVE: '실거래 집행기',
  STOCK_SURFACE: '데스크 서버',
  STOCK_STREAM: '시세 수집기',
  STOCK_BROKER_VIEW: '증권사 조회기',
};

export function serviceName(id: string | null): string {
  return (id !== null && SERVICE_NAME[id]) || '프로세스';
}

const FILE_WORD: Readonly<Record<string, string>> = {
  MISSING: '상태 기록 파일이 없음',
  UNREADABLE: '상태 기록 파일을 읽지 못함',
  STALE: '상태 기록이 멈춤',
};

/**
 * 감독기 실패 문장(영어 원문 — `… exited with code Some(1) after 10 restart(s); limit is 10`)을 한국어 사실로. 원문에 한도가 적혀
 * 있으면 그 수(서버 값), 아니면 "감독기가 실패를 기록함". 원문은 보이지 않는다.
 */
export function faultText(fault: string, restarts: number | null): string {
  const limit = /after (\d+) restart\(s\); limit is (\d+)/.exec(fault);
  if (limit) return `재시작 ${limit[1]}회 — 한도 ${limit[2]}회에 닿아 감독기가 더 띄우지 않음`;
  const exited = /exited with code/.test(fault);
  const tail = restarts !== null && restarts > 0 ? ` · 재시작 ${restarts}회` : '';
  return exited ? `프로세스가 종료됨${tail}` : `감독기가 실패를 기록함${tail} — 자세한 기록은 시스템 › 상태`;
}

function item(key: string, title: string, detail: string | null, critical: boolean, since: string | null = null): CautionItem {
  return { key, kind: 'process', title, detail, severity: critical ? 'critical' : null, since, retry: 'runtimeSystem' };
}

function serviceItems(s: ServiceRow): CautionItem[] {
  const name = serviceName(s.service);
  const key = `proc:${s.state_dir}:${s.service ?? s.file}`;
  // 감독기가 띄우지 않고 맡은 자식(실거래 집행)은 꺼 둔 것이 정상일 수 있다 — 멈춤이 아니라 주의.
  const adopted = s.adopted !== null;
  const sup = s.supervisor;
  if (sup?.running === false) {
    const fault = sup.fault ?? s.fault;
    const detail = [fault ? faultText(fault, sup.restarts) : sup.restarts ? `재시작 ${sup.restarts}회` : null, sup.last_snapshot_at ? `마지막 기록 ${kstStamp(sup.last_snapshot_at)}` : null]
      .filter(Boolean)
      .join(' · ');
    return [item(`${key}:down`, `${name} 멈춤`, detail || null, !adopted, sup.last_snapshot_at)];
  }
  const out: CautionItem[] = [];
  if (s.status !== 'OK') out.push(item(`${key}:file:${s.status}`, `${name} ${FILE_WORD[s.status] ?? '상태 기록 이상'}`, null, false));
  if (sup?.health_stale === true) {
    out.push(item(`${key}:stale`, `${name} 응답 기록이 멈춤`, sup.last_snapshot_at ? `마지막 기록 ${kstStamp(sup.last_snapshot_at)}` : null, false, sup.last_snapshot_at));
  }
  const fault = sup?.fault ?? s.fault;
  if (fault) out.push(item(`${key}:fault`, `${name} 실패 기록`, faultText(fault, sup?.restarts ?? null), false));
  return out;
}

/** 프로세스 램프 항목 — 감독기 · 맡은 자식 · 러너 맥박. 서버 값이 말하는 이상만(정상이면 빈 목록). */
export function processItems(d: RuntimeHealthData): CautionItem[] {
  const out: CautionItem[] = [];
  for (const sup of d.supervisors) {
    const key = `sup:${sup.state_dir}`;
    if (sup.status !== 'OK') out.push(item(`${key}:file:${sup.status}`, `감독기 ${FILE_WORD[sup.status] ?? '상태 기록 이상'}`, null, sup.status !== 'STALE'));
    if (sup.phase === 'FAILED' || sup.phase === 'STOPPED') out.push(item(`${key}:phase:${sup.phase}`, `감독기 ${say('supervisorPhase', sup.phase)}`, null, true));
    if (sup.fault) out.push(item(`${key}:fault`, '감독기 실패 기록', faultText(sup.fault, null), true));
    // 감독기가 맡는다고 적은 자식인데 자식 줄이 없으면 — 그 자식 상태를 데스크가 읽지 못한 것(멈춤이라고 하지 않는다).
    for (const id of sup.services ?? []) {
      if (!d.services.some((s) => s.state_dir === sup.state_dir && s.service === id)) {
        out.push(item(`proc:${sup.state_dir}:${id}:absent`, `${serviceName(id)} 상태 기록 없음`, '감독기가 맡은 자식인데 데스크가 그 상태를 받지 못함', false));
      }
    }
  }
  for (const s of d.services) out.push(...serviceItems(s));
  for (const hb of d.heartbeats ?? []) {
    if (hb.status === 'STALE') out.push(item(`hb:${hb.state_dir}:stale`, '러너 맥박 멈춤', hb.sent_at ? `마지막 맥박 ${kstStamp(hb.sent_at)}` : null, true, hb.sent_at));
    else if (hb.status === 'MISSING') out.push(item(`hb:${hb.state_dir}:missing`, '러너 맥박 기록 없음', '러너가 이 배포 폴더에서 기동된 적 없음', false));
  }
  return out;
}
