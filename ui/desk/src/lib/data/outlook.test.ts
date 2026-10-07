/**
 * `ui.instrument_outlook.v1` — the guard reads a real server answer (isolated `stock-surface` over the
 * real lake, AMD 2026-09-28, S04 scenario built, AI summary READY from the local model), and the one-line
 * conclusions the desk draws from it carry no raw producer code. 2026-10-05: the horizon comparison
 * (`outlook.horizon_compare.v1` — its rule, conclusion, block field, fact and the one summary sentence
 * citing only that fact) is cut from the captured answer, as the server no longer makes it.
 */
import { describe, expect, it } from 'vitest';
import raw from './__fixtures__/instrument_outlook_us.json';
import { parseOutlook } from './outlook';
import { outlookLines, outlookOneLine, ruleRowLabel } from '../pages/analysis/outlookView';

const RAW_CODE = /[A-Z]{2,}_[A-Z0-9_]+/;

describe('ui.instrument_outlook.v1', () => {
  const env = parseOutlook(raw);
  const d = env.data;

  it('parses the server answer and its nested S04 scenario', () => {
    expect(d.market).toBe('US');
    expect(d.conclusions.pattern.code).toBe('BREAKOUT_LIVE');
    expect(d.s04?.status).toBe('SCENARIO');
    expect(d.facts.length).toBeGreaterThan(10);
    expect(d.facts_digest).toMatch(/^[0-9a-f]{64}$/);
  });

  it('every summary sentence cites facts of this bundle', () => {
    expect(d.summary.status).toBe('READY');
    const ids = new Set(d.facts.map((f) => f.id));
    for (const p of d.summary.paragraphs) {
      for (const s of p.sentences) {
        expect(s.fact_ids.length).toBeGreaterThan(0);
        for (const id of s.fact_ids) expect(ids.has(id)).toBe(true);
      }
    }
  });

  it('draws the three conclusion rows in words, not codes — and no horizon comparison', () => {
    const lines = outlookLines(d);
    for (const text of Object.values(lines)) expect(text).not.toMatch(RAW_CODE);
    expect(lines.pattern).toContain('최근 돌파');
    expect(outlookOneLine(d)).not.toMatch(RAW_CODE);
    expect(Object.keys(lines)).toEqual(['pattern', 'scenario', 'gem']);
    expect(d.rules && 'horizon' in d.rules).toBe(false);
    expect(d.facts.some((f) => f.id === 'horizon.compare')).toBe(false);
    for (const rule of Object.values(d.rules ?? {}) as { id?: string; rows?: { code?: string; part?: string }[] }[]) {
      for (const row of rule.rows ?? []) expect(ruleRowLabel(rule.id, row)).not.toMatch(RAW_CODE);
    }
  });

  it('shows no raw code in a fact sentence', () => {
    for (const f of d.facts) expect(f.text, f.id).not.toMatch(RAW_CODE);
  });

  it('a server halt (runner package unreadable) says that reason, not "too few daily bars"', () => {
    // The server's not_ready answer (outlook.rs): status_reason carries the cause, every conclusion code is NOT_READY.
    const halted = {
      ...d,
      status: 'NOT_READY' as const,
      status_reason: { code: 'PACKAGE_UNAVAILABLE', reason: 'runtime.sqlite 세대 10 — 이 표면은 세대 17 만 읽음' },
      conclusions: {
        pattern: { ...d.conclusions.pattern, code: 'NOT_READY', tags: [], detector: null },
        scenario: { s04: { status: 'NOT_READY', code: 'PACKAGE_UNAVAILABLE', state: null }, acc: { code: 'NOT_READY' } },
        hidden_gem: { ...d.conclusions.hidden_gem, code: 'NOT_READY' },
      },
    };
    const lines = outlookLines(halted);
    expect(lines.pattern).toBe('차트 판정 보류 — 러너 패키지를 읽지 못함');
    expect(outlookOneLine(halted)).not.toContain('일봉 부족');
    expect(outlookOneLine(halted)).not.toMatch(RAW_CODE);
    expect(outlookOneLine(halted)).not.toContain('NOT_READY');
  });
});
