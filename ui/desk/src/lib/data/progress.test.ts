/**
 * 진행 표시·요청 공통 규칙 — 경과 시간 문구의 경계(1초 · 5초 · 60초)와 GET 만 짧게 재시도하는 규칙(POST 는 절대 다시 보내지 않음).
 */
import { describe, expect, it } from 'vitest';
import { requestJson } from './http';
import { elapsedText, failureHead, failureText, progressText } from './progress';

describe('진행 한 줄', () => {
  it('1초 전에는 비고(골격만), 1초부터 초, 60초부터 분', () => {
    expect(elapsedText(999)).toBe('');
    expect(elapsedText(1_000)).toBe('1초');
    expect(elapsedText(59_999)).toBe('59초');
    expect(elapsedText(60_000)).toBe('1분');
    expect(elapsedText(65_400)).toBe('1분 5초');
    expect(elapsedText(Number.NaN)).toBe('');
  });

  it('불러오는 중 · N초 → 5초부터 늦어짐, 생성 중은 늦어짐을 붙이지 않는다', () => {
    expect(progressText({ label: '차트', elapsedMs: 400 })).toBeNull();
    expect(progressText({ label: '차트', elapsedMs: 3_200 })).toBe('차트 불러오는 중 · 3초');
    expect(progressText({ label: '차트', elapsedMs: 6_000 })).toBe('차트 불러오는 중 · 6초 · 늦어짐');
    expect(progressText({ label: 'AI 요약', verb: '생성 중', elapsedMs: 12_000 })).toBe('AI 요약 생성 중 · 12초');
  });

  it('서버가 생성 중이라고 알려 준 상태는 1초 전에도 동사를 적는다', () => {
    expect(progressText({ verb: '분석 생성 중 · 대기 2번째', elapsedMs: 0, always: true })).toBe('분석 생성 중 · 대기 2번째');
    expect(progressText({ label: 'AI 요약', verb: '생성 중', detail: '처리 작업 응답 없음', elapsedMs: 2_000, always: true })).toBe(
      'AI 요약 생성 중 · 처리 작업 응답 없음 · 2초',
    );
  });

  it('실패 머리말·사유는 사용자 말(원문은 툴팁)', () => {
    expect(failureHead({ kind: 'http', status: 503 })).toBe('서버 오류');
    expect(failureHead({ kind: 'http', status: 422 })).toBe('요청 거절');
    expect(failureHead({ kind: 'timeout', status: null })).toBe('응답 없음');
    expect(failureText({ kind: 'contract', message: '계약 불일치 — $.data.rows[3]: 숫자 기대' })).toBe('서버 응답을 화면이 읽지 못함');
    expect(failureText({ kind: 'http', message: '시장 값이 KR·US 가 아님' })).toBe('시장 값이 KR·US 가 아님');
  });
});

function reply(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } });
}

describe('요청 공통 계층', () => {
  const noSleep = async () => {};

  it('GET 은 연결 실패·5xx 를 두 번까지 다시 묻는다', async () => {
    const seen: string[] = [];
    const answers: Array<() => Response> = [
      () => {
        throw new TypeError('Failed to fetch');
      },
      () => reply(503, { error_code: 'BUSY', error: '잠시 뒤' }),
      () => reply(200, { ok: 1 }),
    ];
    const fetcher = (async (url: string, init: RequestInit) => {
      seen.push(`${init.method} ${url}`);
      return answers.shift()!();
    }) as unknown as typeof fetch;
    const got = await requestJson('/api/x', { method: 'GET' }, (raw) => raw, { fetcher, sleep: noSleep });
    expect(got).toEqual({ ok: true, value: { ok: 1 }, status: 200 });
    expect(seen).toHaveLength(3);
  });

  it('4xx 는 다시 묻지 않고 서버 사유를 그대로', async () => {
    let n = 0;
    const fetcher = (async () => {
      n++;
      return reply(422, { error_code: 'BAD_MARKET', error: '시장 값이 KR·US 가 아님' });
    }) as unknown as typeof fetch;
    const got = await requestJson('/api/x', { method: 'GET' }, (raw) => raw, { fetcher, sleep: noSleep });
    expect(n).toBe(1);
    expect(got).toEqual({ ok: false, error: { status: 422, code: 'BAD_MARKET', message: '시장 값이 KR·US 가 아님' } });
  });

  it('POST(쓰기)는 연결 실패여도 저절로 다시 보내지 않는다', async () => {
    let n = 0;
    const fetcher = (async () => {
      n++;
      throw new TypeError('Failed to fetch');
    }) as unknown as typeof fetch;
    const got = await requestJson('/api/v1/commands', { method: 'POST', body: '{}' }, (raw) => raw, { fetcher, sleep: noSleep });
    expect(n).toBe(1);
    expect(got.ok).toBe(false);
    expect(!got.ok && got.error.code).toBe('NETWORK');
  });
});
