/**
 * FIX-1021 B8 — 게시 달력(`calendar_lists::compact`)의 압축 모양: 행 `source` → `data.source_dictionary[id]` + `source_id`,
 * 모든 깊이의 `<칸>_blank_reason` 객체 → `data.blank_reasons[id]` + 칸에는 id 문자열, `release_reading` → 읽기 경로
 * (`has_release_reading`), 상한 초과면 지난 일정부터 뺌(`rows_past_trimmed`).
 * 입력 = 생산자 골든(압축 전)을 서버 규칙 그대로 압축한 사본 — 가드가 두 모양을 같은 행으로 읽는지 본다.
 */
import { describe, expect, it } from 'vitest';
import { fixtureTopic } from '../fixtures/index';
import { parseCalendar, parseCalendarReading } from './briefing';
import { ContractError } from './contracts';

type Loose = Record<string, any>;
const golden = (): Loose => structuredClone(fixtureTopic('a', 'calendar')) as Loose;

/** 서버 `compact` 와 같은 일(사전 id 는 차례 번호 12자리 hex — 실제는 정규 JSON 의 SHA-256 앞 12자리). */
function compact(env: Loose): Loose {
  const reasons: Record<string, unknown> = {};
  const sources: Record<string, unknown> = {};
  const ids = new Map<string, string>();
  const idOf = (v: unknown) => {
    const k = JSON.stringify(v);
    if (!ids.has(k)) ids.set(k, ids.size.toString(16).padStart(12, '0'));
    return ids.get(k)!;
  };
  const intern = (v: unknown): void => {
    if (Array.isArray(v)) return v.forEach(intern);
    if (v === null || typeof v !== 'object') return;
    const o = v as Loose;
    for (const [k, x] of Object.entries(o)) {
      if (k.endsWith('_blank_reason') && x !== null && typeof x === 'object' && !Array.isArray(x)) {
        const id = idOf(x);
        reasons[id] = x;
        o[k] = id;
      } else intern(x);
    }
  };
  for (const row of env.data.rows as Loose[]) {
    const reading = row.release_reading;
    delete row.release_reading;
    delete row.release_reading_blank_reason;
    row.has_release_reading = reading !== null && typeof reading === 'object';
    if (Object.hasOwn(row, 'source')) {
      const s = row.source;
      intern(s);
      const id = idOf(s);
      sources[id] = s;
      delete row.source;
      row.source_id = id;
    }
  }
  intern(env.data.rows);
  env.data.source_dictionary = sources;
  env.data.blank_reasons = reasons;
  return env;
}

describe('ui.calendar.v1 게시 압축 모양(FIX-1021 B8)', () => {
  const full = parseCalendar(golden());
  const packed = compact(golden());
  const env = parseCalendar(packed);

  it('압축본에 사전 id 칸이 실제로 있다(시험 입력 확인)', () => {
    const cells = JSON.stringify(packed.data.rows);
    expect(Object.keys(packed.data.blank_reasons).length).toBeGreaterThan(0);
    expect(Object.keys(packed.data.source_dictionary).length).toBeGreaterThan(0);
    expect(cells).toMatch(/_blank_reason":"[0-9a-f]{12}"/);
  });

  it('출처 · 사유를 사전에서 되돌린 행 = 압축 전 행(발표 해석만 읽기 경로로 빠짐)', () => {
    expect(env.data.rows.map((r) => r.id)).toEqual(full.data.rows.map((r) => r.id));
    env.data.rows.forEach((r, i) => {
      const f = full.data.rows[i];
      expect(r.source).toEqual(f.source);
      expect(r.blank_reason).toEqual(f.blank_reason);
      expect(r.expected).toEqual(f.expected);
      expect(r.earnings).toEqual(f.earnings);
      expect(r.release_reading).toBeNull();
      expect(r.has_release_reading).toBe(f.release_reading !== null && f.release_reading !== undefined);
    });
    // 사유 칸에 id 문자열이 남지 않는다(문장으로 풀림).
    expect(JSON.stringify(env.data.rows)).not.toMatch(/"[0-9a-f]{12}"/);
    expect(full.data.rows.every((r) => r.has_release_reading === null)).toBe(true);
  });

  it('사전에 없는 사유 id · 출처 id 는 계약 불일치(짐작하지 않음)', () => {
    const bad = compact(golden());
    const row = (bad.data.rows as Loose[]).find((r) => Object.values(r).some((v) => typeof v === 'string' && /^[0-9a-f]{12}$/.test(v)))!;
    const key = Object.keys(row).find((k) => k.endsWith('_blank_reason') && typeof row[k] === 'string' && /^[0-9a-f]{12}$/.test(row[k]))!;
    row[key] = 'ffffffffffff';
    expect(() => parseCalendar(bad)).toThrow(ContractError);
    const bad2 = compact(golden());
    (bad2.data.rows as Loose[])[0].source_id = 'eeeeeeeeeeee';
    expect(() => parseCalendar(bad2)).toThrow(ContractError);
  });

  it('지난 일정을 뺀 수는 rows_past_trimmed 그대로 · 잘림 표지는 rows_truncated/total_count', () => {
    const cut = compact(golden());
    cut.data.rows_total_count = cut.data.rows.length + 400;
    cut.data.rows_truncated = true;
    cut.data.rows_past_trimmed = 400;
    const parsed = parseCalendar(cut);
    expect(parsed.data.rows_past_trimmed).toBe(400);
    expect(parsed.data.list_cuts).toEqual([{ list: '$.data.rows', total_count: cut.data.rows.length + 400, shown: cut.data.rows.length }]);
    expect(full.data.rows_past_trimmed).toBeNull();
  });
});

describe('ui.calendar_reading.v1', () => {
  const base = { schema: 'ui.calendar_reading.v1', snapshot_id: '0123456789abcdef', generated_at: '2026-10-21T09:00:00Z', source: { kind: 'dynamic', files: [] } };

  it('한 행의 발표 해석 — 구조 그대로, 사유 객체는 문장', () => {
    const env = parseCalendarReading({
      ...base,
      data: { id: 'US:ECON:CPI:2026-10-15', release_reading: { status: 'OBSERVED', summary: { text: '요약' } } },
    });
    expect(env.data.id).toBe('US:ECON:CPI:2026-10-15');
    expect(env.data.release_reading?.status).toBe('OBSERVED');
    expect(env.data.release_reading_blank_reason).toBeNull();
    const none = parseCalendarReading({
      ...base,
      data: { id: 'X', release_reading: null, release_reading_blank_reason: { code: 'NOT_READY', text: '발표 전' } },
    });
    expect(none.data.release_reading).toBeNull();
    expect(none.data.release_reading_blank_reason).toBe('발표 전');
  });
});
