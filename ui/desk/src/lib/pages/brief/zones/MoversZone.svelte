<script lang="ts">
  /**
   * Q 장중 급변 · 상위 종목(v2 장중, V2BriefLive) — 시장 지도 장중 스윕(`ui.atlas_intraday.v1` — 국장 ≈ 2,700 종목 60 s, 미장 상위 표본
   * 90 s)의 값 그대로:
   *   급변 = 분야마다 서버가 고른 오른 · 내린 종목(`fields[].movers`)을 모아 오늘 등락 큰 순(순서만).
   *   상위 = 종목 행(`stocks`)을 거래대금 · 등락률로 정렬(국장 거래대금 = KIS 값, 미장은 서버가 null + 사유).
   * 5분 변화 · 감지 시각 · KIS 거래량 순위(1분 수집 rank_snap)는 라우트가 없어 원인 한 줄로 둔다(화면이 이력을 만들지 않는다).
   */
  import { untrack } from 'svelte';
  import { desk, lookupSymbol } from '../../../data/client.svelte';
  import type { AtlasIntradayData, IntradayMover, IntradayStock } from '../../../data/atlasIntraday';
  import { kstStamp, pct } from '../../../format';
  import { analysisPath } from '../../../nav';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { router } from '../../../router.svelte';
  import Segmented from '../../../widgets/Segmented.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import { V2_ZONES } from '../board';
  import TopicBody from '../TopicBody.svelte';
  import Zone from '../Zone.svelte';
  import { moverPrice } from './movers';
  import { tip } from '../../../shell/tooltip.svelte';

  let { market }: { market: BriefMarket } = $props();

  const topic = $derived(market === 'KR' ? desk.atlasIntradayKr : desk.atlasIntradayUs);
  const topicId = $derived(market === 'KR' ? 'atlasIntradayKr' : 'atlasIntradayUs');
  type Rank = 'turnover' | 'change';
  let rank = $state<Rank>('turnover');
  const N = 8;

  function movers(d: AtlasIntradayData): IntradayMover[] {
    const seen = new Map<string, IntradayMover>();
    for (const f of d.fields) for (const m of [...f.movers.up, ...f.movers.down]) if (!seen.has(m.code)) seen.set(m.code, m);
    return [...seen.values()].sort((a, b) => Math.abs(b.change_pct) - Math.abs(a.change_pct)).slice(0, N);
  }
  const stockMap = (d: AtlasIntradayData) => new Map(d.stocks.map((s) => [s.code, s]));
  function leaders(d: AtlasIntradayData, by: Rank): IntradayStock[] {
    const key = (s: IntradayStock) => (by === 'turnover' ? s.turnover : s.change_bp);
    return d.stocks.filter((s) => key(s) !== null).sort((a, b) => (key(b) as number) - (key(a) as number)).slice(0, N);
  }

  /** 상위 표의 이름 — 분야 급변 행의 이름을 먼저, 없으면 사전에서(코드 그대로 두지 않으려고). */
  const known = $derived.by(() => {
    const out: Record<string, string> = {};
    for (const f of topic.env?.data.fields ?? []) for (const m of [...f.movers.up, ...f.movers.down]) out[m.code] = m.name;
    return out;
  });
  let looked = $state<Record<string, string>>({});
  const asked = new Set<string>();
  $effect(() => {
    const d = topic.env?.data;
    if (!d) return;
    const k = known;
    const mk = market;
    for (const s of leaders(d, rank)) {
      if (k[s.code] || asked.has(`${mk}:${s.code}`)) continue;
      asked.add(`${mk}:${s.code}`);
      void lookupSymbol(mk, s.code).then((r) => {
        const name = r.ref?.name;
        if (name) looked = { ...untrack(() => looked), [s.code]: name };
      });
    }
  });
  const nameOf = (code: string) => known[code] ?? looked[code] ?? code;

  // price_scale = 소수 자릿수(국장 0 · 미장 4) — movers.ts 가 10^scale 로 나눈다(옛 price ÷ scale 은 국장에서 ∞).
  const price = (d: AtlasIntradayData, s: IntradayStock | undefined) => moverPrice(s, d.price_scale, market);
  const won = (v: number | null) => (v === null ? '—' : v >= 1e12 ? `${(v / 1e12).toFixed(2)}조` : `${Math.round(v / 1e8).toLocaleString('ko-KR')}억`);
  const meta = $derived.by(() => {
    const d = topic.env?.data;
    if (!d) return V2_ZONES.Q.model;
    const at = d.as_of ? kstStamp(d.as_of, now.ms) : '수신 시각 없음';
    const st = d.status === 'LIVE' ? '장중' : d.status === 'CLOSED' ? '마지막 정규장' : d.status === 'STALE' ? '지연' : '값 없음';
    return { tone: d.status === 'LIVE' ? ('ok' as const) : ('muted' as const), text: `${st} · ${at} · 종목 ${d.stocks.length.toLocaleString('ko-KR')}`, tip: d.blank_reason ?? `스윕 주기 ${d.source.stock.cadence_s}초` };
  });
  const go = (code: string) => router.navigate(analysisPath(market, code));
</script>

<!-- 폰 메인 = 급변 4종목(승인 시안 Main), 상위 순위 표는 [전체 보기] 시트. -->
<Zone id="Q" title={V2_ZONES.Q.title} {meta}>
  {#snippet body(brief)}
  <TopicBody state={topic} topic={topicId}>
    {#snippet skeleton()}<SkLines lines={8} />{/snippet}
    {#snippet children(env)}
      {@const d = env.data}
      {@const sm = stockMap(d)}
      {#if brief}
        {#if movers(d).length === 0}
          <p class="tv-mut">{d.blank_reason ?? '분야 급변 종목 없음'}</p>
        {:else}
          <table class="tv-tb">
            <tbody>
              {#each movers(d).slice(0, 4) as m (m.code)}
                {@const pc = price(d, sm.get(m.code))}
                <tr>
                  <td><button type="button" class="link" onclick={() => go(m.code)}>{m.name}</button></td>
                  <td class="r" class:tv-mut={pc.reason !== null}>{pc.text}</td>
                  <td class="r" class:up={m.change_pct > 0} class:down={m.change_pct < 0}>{pct(m.change_pct)}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        {/if}
      {:else}
      <div class="two">
        <div>
          <h3 class="sh">급변 <span class="tv-mut">분야별 오른 · 내린 종목 · 오늘 등락 큰 순</span></h3>
          {#if movers(d).length === 0}
            <p class="tv-mut">{d.blank_reason ?? '분야 급변 종목 없음'}</p>
          {:else}
            <table class="tv-tb">
              <thead><tr><th>종목</th><th class="r">현재가</th><th class="r">등락</th>{#if market === 'KR'}<th class="r">거래대금</th>{/if}</tr></thead>
              <tbody>
                {#each movers(d) as m (m.code)}
                  {@const s = sm.get(m.code)}
                  {@const pc = price(d, s)}
                  <tr>
                    <td><button type="button" class="link" onclick={() => go(m.code)}>{m.name}</button></td>
                    <td class="r" class:tv-mut={pc.reason !== null} use:tip={pc.reason}>{pc.text}</td>
                    <td class="r" class:up={m.change_pct > 0} class:down={m.change_pct < 0}>{pct(m.change_pct)}</td>
                    {#if market === 'KR'}<td class="r tv-sub">{won(s?.turnover ?? null)}</td>{/if}
                  </tr>
                {/each}
              </tbody>
            </table>
          {/if}
        </div>
        <div>
          <div class="hd">
            <h3 class="sh">상위</h3>
            <Segmented label="순위 기준" options={[{ id: 'turnover', label: '거래대금' }, { id: 'change', label: '등락률' }]} value={rank} onchange={(v) => (rank = v)} />
          </div>
          {#if rank === 'turnover' && d.turnover_unit === null}
            <p class="tv-gap"><span class="tv-tag">원천 없음</span><span>거래대금 — {d.turnover_blank_reason ?? '이 시장 스윕 값에 거래대금 없음'}</span></p>
          {:else}
            <table class="tv-tb">
              <thead><tr><th class="r" style="width: 22px"></th><th>종목</th><th class="r">현재가</th><th class="r">등락</th>{#if market === 'KR'}<th class="r">대금</th>{/if}</tr></thead>
              <tbody>
                {#each leaders(d, rank) as s, i (s.code)}
                  {@const c = s.change_bp === null ? null : s.change_bp / 100}
                  {@const pc = price(d, s)}
                  <tr>
                    <td class="r tv-mut">{i + 1}</td>
                    <td><button type="button" class="link" onclick={() => go(s.code)}>{nameOf(s.code)}</button></td>
                    <td class="r" class:tv-mut={pc.reason !== null} use:tip={pc.reason}>{pc.text}</td>
                    <td class="r" class:up={c !== null && c > 0} class:down={c !== null && c < 0}>{c === null ? '—' : pct(c)}</td>
                    {#if market === 'KR'}<td class="r tv-sub">{won(s.turnover)}</td>{/if}
                  </tr>
                {/each}
              </tbody>
            </table>
          {/if}
        </div>
      </div>
      {/if}
    {/snippet}
  </TopicBody>
  {/snippet}
</Zone>

<style>
  .two {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(300px, 1fr));
    gap: 12px 32px;
  }

  .sh {
    margin: 0 0 6px;
    font-size: var(--fs-14);
    font-weight: 400;
  }

  .hd {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 6px;
  }

  .hd .sh {
    margin: 0;
  }
</style>
