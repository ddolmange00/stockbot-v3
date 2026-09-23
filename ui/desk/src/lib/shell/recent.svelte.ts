/**
 * 최근 항목(명령 팔레트 "최근" 묶음) — 이 브라우저에만 저장. 종목 이름은 선택 당시 검색 결과(백엔드 값) 그대로 둔다.
 */
import type { SymbolRef } from '../data/contracts';
import { readJson, writeJson } from '../storage';

export interface RecentSymbol {
  kind: 'symbol';
  code: string;
  name: string | null;
  market: string | null;
  analysis_market: string;
  at: number;
}

export interface RecentPage {
  kind: 'page';
  path: string;
  label: string;
  at: number;
}

export type RecentItem = RecentSymbol | RecentPage;

const MAX = 8;

function isRecent(value: unknown): value is RecentItem[] {
  if (!Array.isArray(value)) return false;
  return value.every((v) => {
    if (typeof v !== 'object' || v === null) return false;
    const o = v as Record<string, unknown>;
    if (o.kind === 'symbol') return typeof o.code === 'string' && typeof o.analysis_market === 'string' && typeof o.at === 'number';
    if (o.kind === 'page') return typeof o.path === 'string' && typeof o.label === 'string' && typeof o.at === 'number';
    return false;
  });
}

class Recent {
  items = $state.raw<RecentItem[]>(readJson('recent', isRecent) ?? []);

  private save(next: RecentItem[]): void {
    this.items = next.slice(0, MAX);
    writeJson('recent', this.items);
  }

  addSymbol(ref: SymbolRef & { analysis_market: string }): void {
    const rest = this.items.filter((i) => !(i.kind === 'symbol' && i.code === ref.code && i.analysis_market === ref.analysis_market));
    this.save([
      { kind: 'symbol', code: ref.code, name: ref.name, market: ref.market, analysis_market: ref.analysis_market, at: Date.now() },
      ...rest,
    ]);
  }

  addPage(path: string, label: string): void {
    const rest = this.items.filter((i) => !(i.kind === 'page' && i.path === path));
    this.save([{ kind: 'page', path, label, at: Date.now() }, ...rest]);
  }

  symbols(): RecentSymbol[] {
    return this.items.filter((i): i is RecentSymbol => i.kind === 'symbol');
  }
}

export const recent = new Recent();
