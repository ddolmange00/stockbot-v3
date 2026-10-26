<script lang="ts">
  /**
   * N 섹터 강도(v2 장중, V2BriefLive — 매크로의 섹터 ETF 나열을 여기로 옮김, 정민님 2026-10-21). 원천 = `ui.macro_panel.v1`:
   * 미장 = SECTOR_ETF(SPDR 11 + QQQ — 일봉 20점 · 지도 장중 스윕의 오늘 등락), 국장 = TIGER 200 섹터 ETF 11 은 수집하지 않아
   * (서버 omitted · 스윕 대상 아님) 그 까닭을 적고, 같은 자리에 KR_SECTOR(KIS 업종지수 — 오늘 등락 · 일봉 20점)를 대신 보인다.
   * 변동성 감안 강도(등락 ÷ 20일 σ × √경과)는 서버 계산이 없어 칸 대신 원인 한 줄(화면이 σ 를 계산하지 않는다).
   * 정렬 = 오늘 등락순(값 순서만).
   * 2026-10-25(승인 시안 Main "업종 · 11개 전부"): 행이 12개를 넘으면 강한 6 · 약한 6 만 보이고 [전체 n개]로 펼친다(값은 숨기지 않음).
   */
  import { desk } from '../../../data/client.svelte';
  import type { MacroCell, MacroPanelData } from '../../../data/macroPanel';
  import { kstDay, kstStamp, pct } from '../../../format';
  import { say } from '../../../glossary';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import Sparkline from '../../../widgets/Sparkline.svelte';
  import { viewport } from '../../../shell/viewport.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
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
  /** 접힌 동안 보일 위 · 아래 행 수. */
  const EDGE = 6;
  let all = $state(false);
  const shownRows = (rows: MacroCell[]) => (all || rows.length <= EDGE * 2 ? rows : [...rows.slice(0, EDGE), ...rows.slice(-EDGE)]);
  const barStyle = (v: number) => {
    const w = (Math.min(RANGE, Math.abs(v)) / RANGE) * 50;
    return v >= 0 ? `left: 50%; width: ${w.toFixed(1)}%` : `left: ${(50 - w).toFixed(1)}%; width: ${w.toFixed(1)}%`;
  };
  const sweepAt = (cells: MacroCell[]) => cells.map((c) => c.today?.received_at).filter((x): x is string => !!x).sort().at(-1) ?? null;
  const meta = $derived.by(() => {
    const d = topic.env?.data;
    if (!d) return '';
    const at = sweepAt(rowsOf(d));
    const basis = market === 'KR' ? 'KIS 업종지수' : 'SPDR 섹터 ETF';
    const etf = market === 'KR' ? ` · TIGER 200 섹터 ETF 장중 시세 — ${krEtfOmitted(d) ?? '장중 수집 대상 아님'}` : '';
    // 스윕이 오늘(KST) 것이 아니면(장전 · 주말) "오늘"이라 하지 않고 마지막 정규장 시각으로 밝힌다(2026-10-26 — 지난 값을 오늘 것처럼 보이지 않게).
    const today = at !== null && kstDay(Date.parse(at)) === kstDay(now.ms);
    const when = at === null ? '장중 값 없음' : today ? `${kstStamp(at, now.ms)} · 등락순` : `마지막 정규장 ${kstStamp(at, now.ms)} · 등락순`;
    // 폰 = 한 줄(시각만, 초 없이) — 원천 이름 · 정렬 기준은 툴팁(2026-10-26 폰 점검: 상태 줄이 두 줄로 접히던 것).
    if (viewport.narrow) {
      const short = at === null ? '장중 값 없음' : `${today ? '' : '마지막 정규장 '}${kstStamp(at, now.ms).replace(/:\d\d$/, '')}`;
      return { tone: 'muted' as const, text: short, tip: `${basis} · ${when} · 장중 등락 = 지도 장중 스윕(서버), 20점 = 일봉 종가${etf}` };
    }
    return { tone: 'muted' as const, text: `${basis} · ${when}`, tip: `장중 등락 = 지도 장중 스윕(서버), 20점 = 일봉 종가${etf}` };
  });
</script>

<!-- 폰 메인 = 강한 · 약한 섹터 한 줄(승인 시안 Main), 표 · 20일 추이는 [전체 보기] 시트. ETF 수집 사유는 머리 상태 툴팁(본문 주의 문구 없음). -->
<Zone id="N" title={market === 'KR' ? '섹터 강도 · 업종지수' : '섹터 강도 · SPDR 섹터 ETF 11'} {meta}>
  {#snippet body(brief)}
  <TopicBody state={topic} topic="macroPanel">
    {#snippet skeleton()}<SkLines lines={8} />{/snippet}
    {#snippet children(env)}
      {@const rows = rowsOf(env.data)}
      {#if rows.length === 0}
        <p class="tv-gap"><span class="tv-tag">칸 없음</span><span>{env.data.sections.find((x) => x.id === sectionId)?.blank_reason ?? '서버가 이 구획에 칸을 싣지 않음'}</span></p>
      {:else if brief}
        {@const ranked = rows.map((c) => ({ c, t: todayOf(c) })).filter((x): x is { c: MacroCell; t: number } => x.t !== null)}
        {#if ranked.length >= 2}
          <!-- 폰 요약(2026-10-26 폰 문법) = 강한 둘 · 약한 둘(넷 이하면 전부, 겹치지 않게) — 업종 | 장중 등락, 회색 줄 = 등락 순위. 표 · 20일 추이는 시트. -->
          {@const picks = ranked.length <= 4 ? ranked.map((x, i) => ({ x, rank: i + 1 })) : [...ranked.slice(0, 2).map((x, i) => ({ x, rank: i + 1 })), ...ranked.slice(-2).map((x, i) => ({ x, rank: ranked.length - 1 + i }))]}
          {#each picks as p (p.x.c.id)}
            <PhoneRow title={nameOf(p.x.c)} line="등락 {p.rank}위 / {ranked.length}" value={pct(p.x.t)} valueTone={p.x.t > 0 ? 'up' : p.x.t < 0 ? 'down' : null} />
          {/each}
        {:else}
          <p class="tv-one">장중 등락 값 없음</p>
        {/if}
      {:else}
        <div class="tv-ox">
          <table class="tv-tb m-fit">
            <thead><tr><th>섹터</th><th class="m-hide" style="width: 30%">장중 ±2.5%</th><th class="r">장중</th><th class="r">전 종가 대비</th><th>20일</th></tr></thead>
            <tbody>
              {#each shownRows(rows) as c, i (c.id)}
                {@const t = todayOf(c)}
                {#if !all && rows.length > EDGE * 2 && i === EDGE}
                  <tr class="gap-row"><td colspan="5" class="tv-mut">가운데 {rows.length - EDGE * 2}개 접힘</td></tr>
                {/if}
                <tr>
                  <td class="name wrap" use:tip={`${c.id}${c.date ? ` · 종가 기준 ${c.date}` : ''}`}>{nameOf(c)}</td>
                  <td class="m-hide">{#if t !== null}<span class="tv-bar"><i class={t >= 0 ? 'up' : 'down'} style={barStyle(t)}></i></span>{/if}</td>
                  <td class="r" class:up={t !== null && t > 0} class:down={t !== null && t < 0} use:tip={t === null ? (c.today?.change_pct_blank_reason ?? '오늘 스윕 값 없음') : (c.today?.status_reason ?? null)}>{t === null ? '—' : pct(t)}</td>
                  <td class="r tv-sub" use:tip={c.change_pct === null ? (c.change_pct_blank_reason ?? null) : null}>{c.change_pct === null ? '—' : pct(c.change_pct)}</td>
                  <td style="width: 88px"><Sparkline points={c.points} height={20} label={`${nameOf(c)} 최근 ${c.points.length}점`} /></td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
        {#if rows.length > EDGE * 2}
          <button type="button" class="all" aria-expanded={all} onclick={() => (all = !all)}>{all ? '접기' : `전체 ${rows.length}개`}</button>
        {/if}
      {/if}
    {/snippet}
  </TopicBody>
  {/snippet}
</Zone>

<style>
  .all {
    min-height: 36px;
    margin-top: 4px;
    font-size: var(--fs-14);
    color: var(--ink2);
  }

  .all:hover {
    color: var(--pt);
  }

  @media (max-width: 760px) {
    .all {
      min-height: 44px;
    }
  }
</style>
