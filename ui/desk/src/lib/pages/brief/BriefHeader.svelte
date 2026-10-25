<script lang="ts">
  /**
   * 브리핑 머리줄(§5.1) — 시장 탭 둘(주소 `?m=`, 서브탭 공통). 통합은 없다(2026-10-12 정민님). 탭 이름 = 시장 · 그 시장의 세션 단계 ·
   * 날짜(2026-10-25 정민님 "국장 장 끝나면 국장 탭은 장마감, 미장 탭은 장전" — 승인 시안 BriefPC "국장 · 장마감 10-23 / 미장 · 장전 10-26").
   * 단계는 백엔드 세션(ui.market_session.v1 → phase.ts briefPhases), 장마감 날짜는 그 시장 대표 지수의 확정 거래일(ui.index_strip.v1).
   * 세션을 모르면 시장 이름만. 주소에 시장이 없으면 백엔드 세션이 한 번 고른다(BriefPage → router.followSession).
   */
  import { desk } from '../../data/client.svelte';
  import { currentError } from '../../data/protocol';
  import { router, type BriefMarket } from '../../router.svelte';
  import Segmented from '../../widgets/Segmented.svelte';
  import { PHASE_LABEL, briefPhases, phaseDate } from './phase';

  const NAME: Record<BriefMarket, string> = { KR: '국장', US: '미장' };
  /** 장마감 날짜의 근거 = 시장 대표 지수의 확정 거래일. */
  const MAIN: Record<BriefMarket, string> = { KR: 'KOSPI', US: 'US_SPY' };

  const ms = $derived(desk.marketSession.env?.data ?? null);
  const picks = $derived(briefPhases(ms, currentError(desk.marketSession)?.message ?? null));
  const lastClose = (m: BriefMarket) => desk.indexStrip.env?.data.items.find((it) => it.key === MAIN[m])?.trade_date ?? null;
  const label = (m: BriefMarket) => {
    const p = picks[m].auto;
    if (p === null) return NAME[m];
    const d = phaseDate(ms, m, p, lastClose(m));
    return `${NAME[m]} · ${PHASE_LABEL[p]}${d ? ` ${d}` : ''}`;
  };
  const options = $derived((['KR', 'US'] as const).map((id) => ({ id, label: label(id) })));
</script>

<div class="bh">
  <Segmented label="시장" {options} value={router.briefMarket} onchange={(m) => router.setBriefMarket(m)} />
</div>

<style>
  .bh {
    display: flex;
    align-items: center;
    min-width: 0;
  }
</style>
