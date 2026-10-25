<script lang="ts">
  /**
   * L K200 옵션(v2 브리핑 — 정민님 "옵션 데이터를 녹인다"). 원천 = `ui.macro_panel.v1.k200_options`(KRX 일별 — 한국거래소 통계정보).
   *   그림 · 사실 = K200OptionsBlock 한 곳(근월 행사가별 미결제 막대 · 등가격 IV 기간구조 · IV 스마일 · 월물 표 — FIX-1021 B7, 같은 그림을
   *   두 번 그리지 않는다) + 풋/콜 거래량 20점(변동성 칸 `kr_opt_k200_put_call` 점 — 서버 피처).
   * 맥스페인 · IV 스큐(25Δ) · 미결제 전일 대비 · 미결제 풋/콜 이력 · 장중 체인은 서버 계산 · 수집이 없어 계약 공백 목록에만.
   * `compact` = 장중 — 막대만. 미장 옵션은 허용된 원천이 없어 이 구역을 그리지 않는다(TodayBoard).
   * 2026-10-25(승인 시안 BriefPC 띠 2): 모든 단계에서 전체 폭 두 열(K200OptionsBlock layout brief) — 오른쪽 아래 = 해석 칸 · 풋/콜 20점.
   * 폰 메인 = 요약(풋/콜 미결제 · 등가격 · 콜 IV 세 칸 + 해석 첫 줄), 전체(막대 · 기간구조 · 표)는 [전체 보기] 시트(Zone body).
   * 해석 문장은 서버 몫이다 — `k200_options.reading.lines`(options_chain.rs 고정 규칙: 근월물 · 전체 월물 풋/콜, 미결제 벽, 맥스페인,
   *   IV 스큐 — 문장에 근거 숫자)를 그대로 줄마다 그린다. 문장 없는 줄은 서버 사유를 흐리게(화면이 문장을 짓지 않는다).
   */
  import { desk } from '../../../data/client.svelte';
  import { cellsById, expiryText } from '../../../data/macroPanel';
  import Sparkline from '../../../widgets/Sparkline.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import K200OptionsBlock from '../K200OptionsBlock.svelte';
  import { V2_ZONES } from '../board';
  import TopicBody from '../TopicBody.svelte';
  import Zone from '../Zone.svelte';

  let { compact = false }: { compact?: boolean } = $props();

  const topic = $derived(desk.macroPanel);
  const n2 = (v: number) => v.toLocaleString('ko-KR', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
  const meta = $derived.by(() => {
    const k = topic.env?.data.k200_options;
    if (!k) return V2_ZONES.L.model;
    return { tone: k.stale ? ('warn' as const) : ('muted' as const), text: k.session ? `${k.session} 확정${k.chains[0] ? ` · ${expiryText(k.chains[0].expiry)}` : ''}` : (k.session_blank_reason ?? '옵션 일별 행 없음'), tip: k.attribution };
  });
</script>

<Zone id="L" title={compact ? 'K200 옵션 · 주요 행사가' : V2_ZONES.L.title} {meta}>
  {#snippet body(brief)}
  <TopicBody state={topic} topic="macroPanel">
    {#snippet skeleton()}<SkLines lines={6} />{/snippet}
    {#snippet children(env)}
      {@const pc = cellsById(env.data).get('kr_opt_k200_put_call') ?? null}
      {@const k = env.data.k200_options}
      {#if brief}
        {@const fx = k.expiries.find((e) => e.expiry === k.front_oi?.expiry) ?? k.expiries[0] ?? null}
        <div class="tv-tiles">
          <div><span class="k">풋/콜 미결제</span><span class="v">{k.put_call_oi?.value != null ? n2(k.put_call_oi.value) : '—'}</span></div>
          <div><span class="k">등가격{fx ? ` · ${expiryText(fx.expiry)}` : ''}</span><span class="v">{fx?.atm_strike != null ? n2(fx.atm_strike) : '—'}</span></div>
          <div><span class="k">콜 IV</span><span class="v">{fx?.call_iv != null ? n2(fx.call_iv) : '—'}</span></div>
        </div>
        {@const first = k.reading?.lines.find((l) => l.text)}
        {#if first}<p class="tv-one">{first.text}</p>{/if}
      {:else}
      <K200OptionsBlock k={env.data.k200_options} rule={env.data.rules.k200_options ?? null} {compact} layout={compact ? 'stack' : 'brief'}>
        {#snippet aside()}
          {@const rd = env.data.k200_options.reading}
          {#if rd}
            <div class="rd">
              {#each rd.lines as l, i (i)}
                {#if l.text}<p>{l.text}</p>{:else}<p class="tv-mut">{l.text_blank_reason ?? '서버가 사유를 싣지 않음'}</p>{/if}
              {/each}
            </div>
          {:else}
            <p class="gap">해석 — {env.data.k200_options.reading_blank_reason ?? '이 서버 응답에 해석 칸이 없음 — 서버 갱신 전'}</p>
          {/if}
          {#if pc}
            <div class="pc">
              <div class="sub"><span>풋/콜 비율 · 거래량 · {pc.points.length}거래일</span>{#if pc.value !== null}<span class="tnum">{n2(pc.value)}</span>{/if}</div>
              {#if pc.points.length >= 2}
                <Sparkline points={pc.points} height={80} label="K200 옵션 풋/콜 거래량 비율 최근 {pc.points.length}점" />
              {:else}
                <p class="tv-mut">{pc.value_blank_reason ?? '점이 둘 미만'}</p>
              {/if}
            </div>
          {/if}
        {/snippet}
      </K200OptionsBlock>
      {/if}
    {/snippet}
  </TopicBody>
  {/snippet}
</Zone>

<style>
  .gap {
    margin: 0 0 16px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .rd {
    margin: 0 0 16px;
    font-size: var(--fs-12);
    line-height: 1.5;
    color: var(--ink2);
  }

  .rd p {
    margin: 0 0 4px;
  }

  .pc {
    min-width: 0;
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
</style>
