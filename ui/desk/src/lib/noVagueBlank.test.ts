/**
 * 뭉뚱그린 '모르는 값' 표기 금지(정민님 2026-10-13 04:1x) — 화면 코드(주석 제외)에 '모름 · 알 수 없음 · 미상 · 사유 미제공 ·
 * 번역 없음 · backend contract gap' 과 대체값 `?? '없음'` 이 없어야 한다. 원인은 `blank.ts`(오류 · 지연 · 준비 중 · 판정 불가 · 서버가
 * 사유를 보내지 않음)로, 생산자 없는 칸은 숨기고 시스템 › 계약 공백 목록에. 정리 중인 파일은 ALLOW 에 남고 커밋마다 줄인다.
 */
import { describe, expect, it } from 'vitest';

const sources = import.meta.glob(['./pages/**/*.{svelte,ts}', './shell/**/*.{svelte,ts}', './widgets/**/*.{svelte,ts}', './data/**/*.ts', './glossary.ts'], {
  eager: true,
  query: '?raw',
  import: 'default',
}) as Record<string, string>;

/** 목록·설명 화면 자체와 명세 문서(화면 문구가 아니라 설계 기록)는 뺀다. */
const EXEMPT = [/\.test\.ts$/, /\/spec\.ts$/, /pages\/system\/GapsTab\.svelte$/, /shell\/gaps\.svelte\.ts$/, /pages\/types\.ts$/];

const FORBIDDEN = [/모름/, /알 수 없음/, /미상/, /사유 미제공/, /번역 없음/, /backend contract gap/i, /(\?\?|\|\|) ?['"]없음['"]/];

/** 아직 정리 중인 파일 — 줄어들기만 한다. */
const ALLOW = new Set<string>([]);

function stripComments(src: string): string {
  return src
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/\/\*[\s\S]*?\*\//g, '')
    .replace(/(^|[^:'"`])\/\/.*$/gm, '$1');
}

describe('뭉뚱그린 모르는 값 표기 금지', () => {
  it('화면 코드를 읽었다', () => {
    expect(Object.keys(sources).length).toBeGreaterThan(100);
  });

  it('금지 문구가 남은 파일은 ALLOW 안에만', () => {
    const offenders = Object.entries(sources)
      .filter(([file]) => !EXEMPT.some((re) => re.test(file)))
      .flatMap(([file, src]) => {
        const body = stripComments(src);
        const hits = FORBIDDEN.filter((re) => re.test(body)).map((re) => re.source);
        return hits.length ? [`${file} :: ${hits.join(' | ')}`] : [];
      })
      .filter((line) => !ALLOW.has(line.split(' :: ')[0]));
    expect(offenders).toEqual([]);
  });
});
