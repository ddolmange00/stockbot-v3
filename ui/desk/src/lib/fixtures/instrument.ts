/**
 * §19 종목분석 예제 — 개발 빌드의 `?fixtures=` 와 vitest 전용(운영 번들에 들어가지 않는다).
 * 값은 손으로 쓰지 않는다: Rust 생산자 골든(`rust/stock-host/tests/fixtures/analysis/golden/*.json` — `surface_analysis.rs` 가
 * 실제 생산자 파일·lake 커밋·러너 상태 폴더로 만든 `data`·`files`)을 §14 봉투에 싼다. 골든은 국장 005930 · 미장 NVDA 두 종목
 * (러너 사실은 유니버스 밖 035720 한 건 더)뿐이라, 다른 종목은 "골든 없음"으로 답한다.
 */
import chartKr from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/instrument_chart_kr.json';
import chartUs from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/instrument_chart_us.json';
import consensusKr from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/instrument_consensus_kr.json';
import consensusUs from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/instrument_consensus_us.json';
import evidenceKr from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/instrument_evidence_kr.json';
import evidenceUs from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/instrument_evidence_us.json';
import financialsKr from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/instrument_financials_kr.json';
import financialsUs from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/instrument_financials_us.json';
import flowKr from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/instrument_flow_kr.json';
import flowUs from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/instrument_flow_us.json';
import newsKr from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/instrument_news_kr.json';
import newsUs from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/instrument_news_us.json';
import overviewKr from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/instrument_overview_kr.json';
import overviewUs from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/instrument_overview_us.json';
import relationsKr from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/instrument_relations_kr.json';
import relationsUs from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/instrument_relations_us.json';
import botKr from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/runtime_instrument_kr.json';
import botUntracked from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/runtime_instrument_untracked.json';
import botUs from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/runtime_instrument_us.json';
import quickKr from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/symbol_quick_kr.json';
import quickUs from '../../../../../rust/stock-host/tests/fixtures/analysis/golden/symbol_quick_us.json';
import type { InstrumentRequest, InstrumentSection } from '../data/instrument';
import { FLOW_INTRADAY } from './flowIntraday';

interface Golden {
  data: unknown;
  files: { name: string; path: string; status: string; blank_reason: string | null }[];
}

/** 러너 골든이 평가된 시각(world 시계) — 나머지 골든의 봉투 시각도 같은 값으로 둔다. */
export const INSTRUMENT_GOLDEN_NOW = '2023-11-14T22:13:21Z';

type Pair = { KR: Golden; US: Golden };

const OVERVIEW: Record<InstrumentSection, Pair> = {
  overview: { KR: overviewKr as Golden, US: overviewUs as Golden },
  financials: { KR: financialsKr as Golden, US: financialsUs as Golden },
  news: { KR: newsKr as Golden, US: newsUs as Golden },
  flow: { KR: flowKr as Golden, US: flowUs as Golden },
  consensus: { KR: consensusKr as Golden, US: consensusUs as Golden },
  relations: { KR: relationsKr as Golden, US: relationsUs as Golden },
  evidence: { KR: evidenceKr as Golden, US: evidenceUs as Golden },
};

const SYMBOL = { KR: '005930', US: 'NVDA' } as const;
const SCHEMA = {
  overview: 'ui.instrument_overview.v1',
  chart: 'ui.instrument_chart.v1',
  bot: 'ui.runtime_instrument.v1',
  quick: 'ui.symbol_quick.v1',
} as const;

/** 골든 하나를 §14 봉투로(snapshot_id 는 종류·시장·탭마다 고정값). */
function wrap(kind: keyof typeof SCHEMA, tag: number, golden: Golden) {
  return {
    schema: SCHEMA[kind],
    snapshot_id: `a17a${tag.toString(16).padStart(12, '0')}`,
    generated_at: INSTRUMENT_GOLDEN_NOW,
    source: { kind: kind === 'bot' ? 'RUNTIME' : kind === 'quick' ? 'COMPOSITE' : 'LEGACY_IMPORT', files: golden.files.map((f) => ({ ...f, mtime: null })) },
    data: golden.data,
  };
}

/** 요청 한 건의 골든 봉투(없으면 null). */
export function fixtureInstrument(req: InstrumentRequest): unknown {
  const known = SYMBOL[req.market] === req.symbol;
  const m = req.market === 'KR' ? 0 : 1;
  switch (req.kind) {
    case 'researchHistory':
      return null; // Historical records require the archive fixture, never latest-cache reconstruction.
    case 'overview':
      return known ? wrap('overview', 0x100 + m * 16 + Object.keys(OVERVIEW).indexOf(req.section), OVERVIEW[req.section][req.market]) : null;
    case 'chart':
      return known ? wrap('chart', 0x200 + m, (req.market === 'KR' ? chartKr : chartUs) as Golden) : null;
    case 'bot':
      if (req.market === 'KR' && req.symbol === '035720') return wrap('bot', 0x302, botUntracked as Golden);
      return known ? wrap('bot', 0x300 + m, (req.market === 'KR' ? botKr : botUs) as Golden) : null;
    case 'quick':
      return known ? wrap('quick', 0x400 + m, (req.market === 'KR' ? quickKr : quickUs) as Golden) : null;
    case 'fundHolders':
    case 'fund':
    case 'fundOverlap':
      return null; // N-PORT 경로의 Rust 골든(8f surface 단계) 전 — 화면 시험은 계획서 예시 JSON(data/nport.test.ts).
    case 'flowIntraday': {
      // DESK-1018 C6 손 견본(`flowIntraday.ts`) — Rust 골든은 G4 생산.
      if (!known) return null;
      const g = FLOW_INTRADAY[req.market];
      return {
        schema: 'ui.instrument_flow_intraday.v1',
        snapshot_id: `a17a${(0x500 + m).toString(16).padStart(12, '0')}`,
        generated_at: INSTRUMENT_GOLDEN_NOW,
        source: { kind: 'LEGACY_IMPORT', files: g.files.map((f) => ({ ...f, mtime: null })) },
        data: g.data,
      };
    }
  }
}

export const FIXTURE_INSTRUMENT_SCOPE = 'FIXTURE 골든 = 국장 005930 · 미장 NVDA(러너 사실은 유니버스 밖 035720 한 건 더)';
