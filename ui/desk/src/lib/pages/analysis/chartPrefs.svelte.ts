/**
 * 차트 보기 편의 상태(이 뷰어만) — 분봉에 장외 세션을 넣을지, 미장에서 TradingView 보조 차트를 볼지. 브라우저 저장소에 남긴다.
 * 무엇을 그릴지만 정한다: 봉 값은 서버(lake · 수집기 캐시)와 TradingView 위젯(자기 데이터) 그대로다.
 */
import { readJson, writeString } from '../../storage';

const KEY = 'analysis.chart';

export interface ChartPrefs {
  /** 분봉에 장외 세션(프리·애프터·주간거래) 포함 — 기본 켬. */
  ext: boolean;
  /** 미장 차트 칸: 우리 데이터 차트('ours') 또는 TradingView 위젯('tv'). */
  view: 'ours' | 'tv';
}

const DEFAULT: ChartPrefs = { ext: true, view: 'ours' };

function isPrefs(value: unknown): value is ChartPrefs {
  if (typeof value !== 'object' || value === null) return false;
  const v = value as Record<string, unknown>;
  return typeof v.ext === 'boolean' && (v.view === 'ours' || v.view === 'tv');
}

export const chartPrefs = $state<ChartPrefs>({ ...(readJson(KEY, isPrefs) ?? DEFAULT) });

function save(): void {
  writeString(KEY, JSON.stringify({ ...chartPrefs }));
}

export function toggleExt(): void {
  chartPrefs.ext = !chartPrefs.ext;
  save();
}

export function setView(view: ChartPrefs['view']): void {
  chartPrefs.view = view;
  save();
}
