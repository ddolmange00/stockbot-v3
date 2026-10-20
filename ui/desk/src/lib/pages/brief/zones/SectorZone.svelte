<script lang="ts">
  /**
   * N 섹터 강도(v2 장중, V2BriefLive — 매크로의 섹터 ETF 나열을 여기로 옮김, 정민님 2026-10-21). 원천 = `ui.macro_panel.v1`:
   * 미장 = SECTOR_ETF(SPDR 11 + QQQ — 일봉 20점 · 지도 장중 스윕의 오늘 등락), 국장 = TIGER 200 섹터 ETF 11 은 수집하지 않아
   * (서버 omitted · 스윕 대상 아님) 그 까닭을 적고, 같은 자리에 KR_SECTOR(KIS 업종지수 — 오늘 등락 · 일봉 20점)를 대신 보인다.
   * 변동성 감안 강도(등락 ÷ 20일 σ × √경과)는 서버 계산이 없어 칸 대신 원인 한 줄(화면이 σ 를 계산하지 않는다).
   * 정렬 = 오늘 등락순(값 순서만).
   */
  import { desk } from '../../../data/client.svelte';
  import type { MacroCell, MacroPanelData } from '../../../data/macroPanel';
  import { kstStamp, pct } from '../../../format';
  import { say } from '../../../glossary';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import Sparkline from '../../../widgets/Sparkline.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import { V2_ZONES } from '../board';
  import TopicBody from '../TopicBody.svelte';
  import Zone from '../Zone.svelte';

  let { market }: { market: BriefMarket } = $props();

  const topic = $derived(desk.macroPanel);
  const sectionId = $derived(market === 'KR' ? 'KR_SECTOR' : 'SECTOR_ETF');
  const nameOf = (c: MacroCell) => (c.kind === 'D1_LANE' ? (c.name ?? c.id) : say('macroItem', c.id, c.id));
  const todayOf = (c: MacroCell) => c.today?.change_pct ?? null;
  function rowsOf(d: MacroPanelData): MacroCell[] {
    const s = d.sections.find((x) => x.id === sectionId);
    return [...(s?.cells ?? [])].sort((a, b) => (todayOf(b) ?? -Infinity) - (todayOf(a) ?? -Infinity));
  }
  /** 국장 TIGER 섹터 ETF 를 뺀 서버 사유(omitted) — 없으면 null. */
  function krEtfOmitted(d: MacroPanelData): string | null {
    const o = d.omitted.find((x) => x.items.some((i) => /TIGER|kr_sector_etf/i.test(i)) || /TIGER|kr_sector_etf/i.test(x.code));
    return o ? o.reason : null;
  }
  const RANGE = 2.5;
  const barStyle = (v: number) => {
    const w = (Math.min(RANGE, Math.abs(v)) / RANGE) * 50;
    return v >= 0 ? `left: 50%; width: ${w.toFixed(1)}%` : `left: ${(50 - w).toFixed(1)}%; width: ${w.toFixed(1)}%`;
  };
  const sweepAt = (cells: MacroCell[]) => cells.map((c) => c.today?.received_at).filter((x): x is string => !!x).sort().at(-1) ?? null;
  const meta = $derived.by(() => {
    const d = topic.env?.data;
    if (!d) return V2_ZONES.N.model;
    const at = sweepAt(rowsOf(d));
    const basis = market === 'KR' ? 'KIS 업종지수' : 'SPDR 섹터 ETF';
    return { tone: 'muted' as const, text: `${basis}${at ? ` · ${kstStamp(at, now.ms)}` : ' · 장중 스윕 값 없음'} · 오늘 등락순`, tip: '오늘 등락 = 지도 장중 스윕(서버), 20점 = 일봉 종가' };
  });
</script>

<Zone id="N" title={market === 'KR' ? '섹터 강도 · 업종지수' : '섹터 강도 · SPDR 섹터 ETF 11'} {meta}>
  <TopicBody state={topic} topic="macroPanel">
    {#snippet skeleton()}<SkLines lines={8} />{/snippet}
    {#snippet children(env)}
      {@const rows = rowsOf(env.data)}
      {#if market === 'KR'}
        <p class="tv-gap first">
          <span class="tv-tag">수집기 없음</span>
          <span>TIGER 200 섹터 ETF 11 장중 시세 — {krEtfOmitted(env.data) ?? '지도 장중 스윕 대상이 아니고 일봉 수집 lane 도 없다'}. 아래는 같은 목적의 KIS 업종지수.</span>
        </p>
      {/if}
      {#if rows.length === 0}
        <p class="tv-gap"><span class="tv-tag">칸 없음</span><span>{env.data.sections.find((x) => x.id === sectionId)?.blank_reason ?? '서버가 이 구획에 칸을 싣지 않음'}</span></p>
      {:else}
        <div class="tv-ox">
          <table class="tv-tb" style="min-width: 620px">
            <thead><tr><th>섹터</th><th style="width: 30%">오늘 ±2.5%</th><th class="r">오늘</th><th class="r">전 종가 대비</th><th>20일</th></tr></thead>
            <tbody>
              {#each rows as c (c.id)}
                {@const t = todayOf(c)}
                <tr>
                  <td class="name" use:tip={`${c.id}${c.date ? ` · 종가 기준 ${c.date}` : ''}`}>{nameOf(c)}</td>
                  <td>{#if t !== null}<span class="tv-bar"><i class={t >= 0 ? 'up' : 'down'} style={barStyle(t)}></i></span>{/if}</td>
                  <td class="r" class:up={t !== null && t > 0} class:down={t !== null && t < 0} use:tip={t === null ? (c.today?.change_pct_blank_reason ?? '오늘 스윕 값 없음') : (c.today?.status_reason ?? null)}>{t === null ? '—' : pct(t)}</td>
                  <td class="r tv-sub" use:tip={c.change_pct === null ? (c.change_pct_blank_reason ?? null) : null}>{c.change_pct === null ? '—' : pct(c.change_pct)}</td>
                  <td style="width: 88px"><Sparkline points={c.points} height={20} label={`${nameOf(c)} 최근 ${c.points.length}점`} /></td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
      <p class="tv-gap"><span class="tv-tag">계약 공백</span><span>변동성 감안 강도(등락 ÷ 20일 일간 σ × √경과) · 섹터 ETF 거래대금 · 10분 흐름 — 서버 계산 · 1분 스냅(sector_index_snap) 라우트가 없다</span></p>
    {/snippet}
  </TopicBody>
</Zone>

<style>
  .first {
    margin: 0 0 10px;
  }
</style>
