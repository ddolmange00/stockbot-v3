/**
 * `ui.instrument_outlook.v1` — the guard reads a real server answer (isolated `stock-surface` over the
 * real lake, AMD 2026-09-28, S04 scenario built, AI summary READY from the local model), and the one-line
 * conclusions the desk draws from it carry no raw producer code.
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

  it('draws the four conclusion rows in words, not codes', () => {
    const lines = outlookLines(d);
    for (const text of Object.values(lines)) expect(text).not.toMatch(RAW_CODE);
    expect(lines.pattern).toContain('최근 돌파');
    expect(outlookOneLine(d)).not.toMatch(RAW_CODE);
    for (const rule of Object.values(d.rules ?? {}) as { id?: string; rows?: { code?: string; part?: string }[] }[]) {
      for (const row of rule.rows ?? []) expect(ruleRowLabel(rule.id, row)).not.toMatch(RAW_CODE);
    }
  });

  it('shows no raw code in a fact sentence', () => {
    for (const f of d.facts) expect(f.text, f.id).not.toMatch(RAW_CODE);
  });
});
