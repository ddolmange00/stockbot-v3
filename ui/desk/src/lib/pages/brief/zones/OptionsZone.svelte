<script lang="ts">
  /**
   * L K200 옵션(v2 브리핑 — 정민님 "옵션 데이터를 녹인다"). 원천 = `ui.macro_panel.v1.k200_options`(KRX 일별 — 한국거래소 통계정보).
   *   위 = 월물 사실(K200OptionsBlock — 풋/콜 거래량·미결제 · 월물별 등가격 IV · 최대 미결제 행사가, 출처 문구 포함).
   *   그림 = 근월 체인(`chains[0].rows` — 등가격 ± 행사가): 행사가별 콜 미결제(위 · 빨강) · 풋 미결제(아래 · 파랑) 막대 + 기초 종가 선,
   *   IV 스마일(콜 · 풋 IV 선), 풋/콜 거래량 20점(변동성 칸 `kr_opt_k200_put_call` 점 — 서버 피처).
   * 맥스페인 · IV 스큐(25Δ) · 미결제 전일 대비 · 미결제 풋/콜 이력 · 장중 체인은 서버 계산 · 수집이 없어 원인 한 줄(화면이 계산하지 않는다).
   * `compact` = 장중 — 사실 표 없이 그림과 원인만.
   */
  import { desk } from '../../../data/client.svelte';
  import { cellsById, expiryText, type K200Options, type OptionChain } from '../../../data/macroPanel';
  import type { BriefMarket } from '../../../router.svelte';
  import Sparkline from '../../../widgets/Sparkline.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import K200OptionsBlock from '../K200OptionsBlock.svelte';
  import { V2_ZONES } from '../board';
  import TopicBody from '../TopicBody.svelte';
  import Zone from '../Zone.svelte';

  let { market, compact = false }: { market: BriefMarket; compact?: boolean } = $props();

  const topic = $derived(desk.macroPanel);
  const W = 700;
  const H = 180;
  const MID = H / 2;

  interface Chart {
    chain: OptionChain;
    bars: { x: number; w: number; call: number; put: number; strike: number; atm: boolean; callOi: number | null; putOi: number | null }[];
    kx: number | null;
    maxCall: number | null;
    maxPut: number | null;
    labels: { x: number; t: string; atm: boolean }[];
    iv: { call: string; put: string; lo: number; hi: number; kx: number | null } | null;
  }

  function chart(k: K200Options): Chart | null {
    const chain = k.chains[0];
    if (!chain || chain.rows.length < 2) return null;
    const rows = [...chain.rows].sort((a, b) => a.strike - b.strike);
    const lo = rows[0].strike;
    const hi = rows[rows.length - 1].strike;
    const span = hi - lo || 1;
    const slot = W / rows.length;
    const xOf = (s: number) => slot / 2 + ((s - lo) / span) * (W - slot);
    const max = Math.max(1, ...rows.map((r) => Math.max(r.call.open_interest ?? 0, r.put.open_interest ?? 0)));
    const bw = Math.max(2, slot * 0.64);
    const bars = rows.map((r) => ({
      x: xOf(r.strike) - bw / 2,
      w: bw,
      call: ((r.call.open_interest ?? 0) / max) * (MID - 6),
      put: ((r.put.open_interest ?? 0) / max) * (MID - 6),
      strike: r.strike,
      atm: r.atm,
      callOi: r.call.open_interest,
      putOi: r.put.open_interest,
    }));
    const pick = (side: 'call' | 'put') => rows.reduce<number | null>((best, r) => ((r[side].open_interest ?? -1) > (best === null ? -1 : (rows.find((x) => x.strike === best)![side].open_interest ?? -1)) ? r.strike : best), null);
    const step = Math.max(1, Math.ceil(rows.length / 14));
    const labels = rows.filter((_, i) => i % step === 0 || rows[i].atm).map((r) => ({ x: xOf(r.strike), t: String(r.strike), atm: r.atm }));
    const kx = k.underlying !== null && k.underlying >= lo && k.underlying <= hi ? xOf(k.underlying) : null;
    // IV 스마일 — 값이 있는 행만 잇는다(빈 행은 건너뜀 · 0 으로 두지 않음).
    const ivs = rows.flatMap((r) => [r.call.iv, r.put.iv]).filter((v): v is number => v !== null);
    let iv: Chart['iv'] = null;
    if (ivs.length >= 2) {
      const ilo = Math.min(...ivs);
      const ihi = Math.max(...ivs);
      const isp = ihi - ilo || 1;
      const IW = 360;
      const IH = 130;
      const ix = (s: number) => ((s - lo) / span) * IW;
      const iy = (v: number) => 6 + ((ihi - v) / isp) * (IH - 12);
      const path = (side: 'call' | 'put') => {
        const pts = rows.filter((r) => r[side].iv !== null);
        return pts.map((r, i) => `${i === 0 ? 'M' : 'L'}${ix(r.strike).toFixed(1)} ${iy(r[side].iv as number).toFixed(1)}`).join('');
      };
      iv = { call: path('call'), put: path('put'), lo: ilo, hi: ihi, kx: k.underlying !== null && k.underlying >= lo && k.underlying <= hi ? ix(k.underlying) : null };
    }
    return { chain, bars, kx, maxCall: pick('call'), maxPut: pick('put'), labels, iv };
  }

  const n2 = (v: number) => v.toLocaleString('ko-KR', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
  const ivText = (v: number) => `${v.toFixed(1)}%`; // KRX IV = 백분율 값 그대로(월물 표와 같은 단위)
  const meta = $derived.by(() => {
    const k = topic.env?.data.k200_options;
    if (!k) return V2_ZONES.L.model;
    return { tone: k.stale ? ('warn' as const) : ('muted' as const), text: k.session ? `${k.session} 확정${k.chains[0] ? ` · ${expiryText(k.chains[0].expiry)}` : ''}` : (k.session_blank_reason ?? '옵션 일별 행 없음'), tip: k.attribution };
  });
</script>

<Zone id="L" title={market === 'US' ? '미장 옵션' : compact ? 'K200 옵션 · 주요 행사가' : V2_ZONES.L.title} meta={market === 'US' ? '원천 없음' : meta}>
  {#if market === 'US'}
    <p class="tv-gap"><span class="tv-tag">원천 없음</span><span>미장 옵션 — 허용된 무료 원천이 없다(유료만). 미장 변동성은 VIX(매크로).</span></p>
  {:else}
    <TopicBody state={topic} topic="macroPanel">
      {#snippet skeleton()}<SkLines lines={6} />{/snippet}
      {#snippet children(env)}
        {@const k = env.data.k200_options}
        {@const c = chart(k)}
        {#if !compact}<K200OptionsBlock {k} rule={env.data.rules.k200_options ?? null} />{/if}
        {#if c === null}
          <p class="tv-gap"><span class="tv-tag">체인 없음</span><span>행사가별 체인 — {k.chains[0]?.rows_blank_reason ?? k.session_blank_reason ?? '근월 체인 행이 둘 미만'}</span></p>
        {:else}
          <div class="lgd">
            <span>행사가별 미결제약정 · {expiryText(c.chain.expiry)}</span>
            <span class="tv-lg"><i style="background: var(--up); width: 8px; height: 8px"></i>콜 위{#if c.maxCall !== null} · 최대 {c.maxCall}{/if}</span>
            <span class="tv-lg"><i style="background: var(--down); width: 8px; height: 8px"></i>풋 아래{#if c.maxPut !== null} · 최대 {c.maxPut}{/if}</span>
            {#if k.underlying !== null}<span class="tv-lg"><i style="background: var(--pt); width: 2px; height: 12px"></i>K200 {k.session} 종가 {n2(k.underlying)}</span>{/if}
          </div>
          <svg viewBox="0 0 {W} {H}" preserveAspectRatio="none" class="oi" role="img" aria-label="행사가 {c.bars[0].strike}–{c.bars[c.bars.length - 1].strike} 콜 · 풋 미결제약정{c.maxCall !== null ? `, 콜 최대 ${c.maxCall}` : ''}{c.maxPut !== null ? `, 풋 최대 ${c.maxPut}` : ''}">
            <line x1="0" x2={W} y1={MID} y2={MID} stroke="var(--line2)" vector-effect="non-scaling-stroke" />
            {#each c.bars as b (b.strike)}
              <rect x={b.x} y={MID - b.call} width={b.w} height={b.call} fill="var(--up)" opacity={b.strike === c.maxCall ? 0.95 : 0.7}><title>{b.strike} 콜 미결제 {b.callOi?.toLocaleString('ko-KR') ?? '값 없음'}</title></rect>
              <rect x={b.x} y={MID} width={b.w} height={b.put} fill="var(--down)" opacity={b.strike === c.maxPut ? 0.95 : 0.7}><title>{b.strike} 풋 미결제 {b.putOi?.toLocaleString('ko-KR') ?? '값 없음'}</title></rect>
            {/each}
            {#if c.kx !== null}<line x1={c.kx} x2={c.kx} y1="0" y2={H} stroke="var(--pt)" stroke-width="2" vector-effect="non-scaling-stroke" />{/if}
          </svg>
          <div class="axis tnum" aria-hidden="true">
            {#each c.labels as l (l.t)}<span style:left="{(l.x / W) * 100}%" class:atm={l.atm}>{l.t}</span>{/each}
          </div>
          {#if !compact}
            <div class="pair">
              <div>
                <div class="sub"><span>IV 스마일 · {expiryText(c.chain.expiry)}</span><span class="tv-lg"><i style="background: var(--up)"></i>콜</span><span class="tv-lg"><i style="background: var(--down)"></i>풋</span></div>
                {#if c.iv}
                  <div class="rel">
                    <svg viewBox="0 0 360 130" preserveAspectRatio="none" class="iv" role="img" aria-label="행사가별 내재변동성">
                      {#if c.iv.kx !== null}<line x1={c.iv.kx} x2={c.iv.kx} y1="0" y2="130" stroke="var(--pt)" stroke-width="1.5" vector-effect="non-scaling-stroke" />{/if}
                      <path d={c.iv.put} fill="none" stroke="var(--down)" stroke-width="1.6" vector-effect="non-scaling-stroke" />
                      <path d={c.iv.call} fill="none" stroke="var(--up)" stroke-width="1.6" vector-effect="non-scaling-stroke" />
                    </svg>
                    <span class="yl top tnum">{ivText(c.iv.hi)}</span>
                    <span class="yl bot tnum">{ivText(c.iv.lo)}</span>
                  </div>
                {:else}
                  <p class="tv-mut">행사가 IV 값이 둘 미만 — KRX 체인 행에 IV 없음</p>
                {/if}
              </div>
              <div>
                {#if cellsById(env.data).get('kr_opt_k200_put_call')}
                  {@const pc = cellsById(env.data).get('kr_opt_k200_put_call')!}
                  <div class="sub"><span>풋/콜 비율 · 거래량 · {pc.points.length}거래일</span>{#if pc.value !== null}<span class="tnum">{n2(pc.value)}</span>{/if}</div>
                  {#if pc.points.length >= 2}
                    <Sparkline points={pc.points} height={130} label="K200 옵션 풋/콜 거래량 비율 최근 {pc.points.length}점" />
                  {:else}
                    <p class="tv-mut">{pc.value_blank_reason ?? '점이 둘 미만'}</p>
                  {/if}
                {:else}
                  <p class="tv-mut">풋/콜 이력 칸 없음 — 매크로 변동성 구획에 kr_opt_k200_put_call 이 없다</p>
                {/if}
              </div>
            </div>
          {/if}
        {/if}
        <p class="tv-gap"><span class="tv-tag">계약 공백</span><span>맥스페인 · IV 스큐(풋25Δ−콜25Δ) · 미결제 전일 대비 · 미결제 풋/콜 20일 · 장중 체인(실시간 벽 이동) — 서버 계산 · 장중 옵션 수집이 없다{compact ? ' · 그림은 전 거래일 확정 체인' : ''}</span></p>
        {#if compact}<p class="tv-mut src">{k.attribution}</p>{/if}
      {/snippet}
    </TopicBody>
  {/if}
</Zone>

<style>
  .lgd {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 16px;
    align-items: center;
    margin: 14px 0 6px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .oi {
    display: block;
    width: 100%;
    height: 180px;
  }

  .axis {
    position: relative;
    height: 16px;
    margin-top: 4px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .axis span {
    position: absolute;
    transform: translateX(-50%);
    white-space: nowrap;
  }

  .axis .atm {
    color: var(--ink);
  }

  .pair {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
    gap: 16px 32px;
    margin-top: 18px;
  }

  .sub {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: baseline;
    gap: 4px 12px;
    font-size: var(--fs-12);
    color: var(--ink3);
    margin-bottom: 4px;
  }

  .rel {
    position: relative;
  }

  .iv {
    display: block;
    width: 100%;
    height: 130px;
  }

  .yl {
    position: absolute;
    left: 0;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .yl.top {
    top: 0;
  }

  .yl.bot {
    bottom: 0;
  }

  .src {
    margin: 6px 0 0;
  }
</style>
