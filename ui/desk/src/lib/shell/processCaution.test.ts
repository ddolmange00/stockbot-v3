/**
 * 프로세스 램프(FIX-1025 E1) — Rust 생산자 골든(`runtime_health.json`)을 가드에 통과시킨 뒤 판정한다. 판정은 감독기 · 러너가 적은
 * 값 그대로이고, 글에는 서비스 id · 실패 원문(영어)이 없다.
 */
import { describe, expect, it, vi } from 'vitest';
import { fixtureTopic } from '../fixtures/index';
import { parseRuntimeHealth, type RuntimeHealthData } from '../data/runtime';
import { faultText, processItems } from './processCaution';

vi.hoisted(() => {
  vi.stubGlobal('localStorage', { getItem: () => null, setItem: () => undefined, removeItem: () => undefined });
});

// eslint 없는 테스트 전용 느슨한 모양 — 골든 복사본을 고쳐 판정을 본다.
type Loose = Record<string, any>;
const raw = (): Loose => structuredClone(fixtureTopic('a', 'runtimeSystem')) as Loose;
const health = (r: Loose): RuntimeHealthData => parseRuntimeHealth(r).data;
const LIMIT_FAULT = 'STOCK_STREAM exited with code Some(1) after 10 restart(s); limit is 10';

const { onBand, deriveCaution } = await import('./caution.svelte');

describe('프로세스 램프 — 서버 값만', () => {
  it('골든(셋 다 가동 · 맥박 살아 있음) = 항목 없음(거짓 경보 0)', () => {
    expect(processItems(health(raw()))).toEqual([]);
  });

  it('멈춘 자식 = "〈이름〉 멈춤" + 재시작 한도(원문의 수) · 띠에 오른다 · 코드 글자 없음', () => {
    const r = raw();
    const svc = r.data.services.find((s: Loose) => s.service === 'STOCK_RUNTIME');
    svc.supervisor.running = false;
    svc.supervisor.restarts = 10;
    svc.supervisor.fault = LIMIT_FAULT;
    const items = processItems(health(r));
    expect(items).toHaveLength(1);
    expect(items[0]).toMatchObject({ kind: 'process', title: '러너 멈춤', severity: 'critical', retry: 'runtimeSystem' });
    expect(items[0].detail).toContain('한도 10회');
    expect(`${items[0].title} ${items[0].detail}`).not.toMatch(/STOCK_|exited|Some\(/);
    expect(onBand(items[0])).toBe(true);
  });

  it('응답 기록 멈춤 · 상태 파일 이상 · 실패 기록은 띠 밖(목록 · 램프만)', () => {
    const r = raw();
    const svc = r.data.services.find((s: Loose) => s.service === 'STOCK_EXECD');
    svc.supervisor.health_stale = true;
    svc.status = 'STALE';
    const items = processItems(health(r));
    expect(items.map((i) => i.title)).toEqual(['집행기 상태 기록이 멈춤', '집행기 응답 기록이 멈춤']);
    expect(items.every((i) => !onBand(i))).toBe(true);
  });

  it('감독기가 맡는다고 적은 자식의 줄이 없으면 "상태 기록 없음"(멈춤이라고 하지 않는다)', () => {
    const r = raw();
    r.data.supervisors[0].services = [...(r.data.supervisors[0].services ?? []), 'STOCK_STREAM'];
    const items = processItems(health(r));
    expect(items.map((i) => i.title)).toEqual(['시세 수집기 상태 기록 없음']);
    expect(items[0].severity).toBeNull();
  });

  it('러너 맥박 STALE(서버 판정) = 멈춤 · 띠에', () => {
    const r = raw();
    r.data.heartbeats[0].status = 'STALE';
    const items = processItems(health(r));
    expect(items.map((i) => i.title)).toEqual(['러너 맥박 멈춤']);
    expect(onBand(items[0])).toBe(true);
  });

  it('주의 목록에 들어간다 — 모델을 못 받았으면 그렇다고 한 건', () => {
    const r = raw();
    r.data.services[0].supervisor.running = false;
    const env = parseRuntimeHealth(r);
    const ws = { status: 'open', seq: 1, helloMs: 5, helloAt: 1, lastMessageAt: 1, reason: null, retryAt: null, downSince: null, gaps: 0, rejected: 0 } as const;
    const idle = { kind: 'idle' } as never;
    const view = deriveCaution(idle, idle, ws, false, null, { kind: 'ready', env, receivedAt: 0, checkedAt: 0 });
    expect(view.items.some((i) => i.kind === 'process' && i.title.endsWith('멈춤'))).toBe(true);
  });

  it('실패 원문 → 한국어 사실(원문은 보이지 않음)', () => {
    expect(faultText(LIMIT_FAULT, 10)).toBe('재시작 10회 — 한도 10회에 닿아 감독기가 더 띄우지 않음');
    expect(faultText('STOCK_EXECD exited with code Some(3)', 2)).toBe('프로세스가 종료됨 · 재시작 2회');
    expect(faultText('something else', null)).toBe('감독기가 실패를 기록함 — 자세한 기록은 시스템 › 상태');
  });
});
