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
   *   IV 스큐 — 문장에 근거 숫자)를 그대로 줄마다 그린다. 문장 없는 줄 · 해석 칸이 없는 응답 · 점이 둘 미만인 추이는 그리지 않는다
   *   (2026-10-26 정민님 폰 점검 — 서버 사유 문장으로 칸을 채우지 않는다. 화면이 문장을 짓지도 않는다).
   * 폰 요약 첫 칸 = 전 월물 미결제 풋/콜(`put_call_oi`) — 아래 해석 첫 줄은 근월물 풋/콜이라 이름에 "전 월물"을 밝힌다(두 값이 달라 보이지 않게).
   * 맨 위 한 줄(정민님 2026-10-27 "그 수치가 나타내는게 뭔지 위험한지 호재인지 간단해석") = `ui.market_direction.v1` `options_read` —
   *   변동성 수준(VKOSPI 이력 중 위치) · 전 월물 풋/콜 미결제의 최근 순위 · 우호/중립/경계(점 색만). 문장은 서버 그대로.
   */
  import { desk } from '../../../data/client.svelte';
  import { cellsById, expiryText } from '../../../data/macroPanel';
  import { leanTone } from '../../../data/marketDirection';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import Sparkline from '../../../widgets/Sparkline.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import K200OptionsBlock from '../K200OptionsBlock.svelte';
  import { V2_ZONES } from '../board';
  import TopicBody from '../TopicBody.svelte';
  import Zone from '../Zone.svelte';

  let { compact = false }: { compact?: boolean } = $props();

  const topic = $derived(desk.macroPanel);
  const read = $derived(desk.marketDirection.env?.data.options_read ?? null);
  const n2 = (v: number) => v.toLocaleString('ko-KR', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
  const meta = $derived.by(() => {
    const k = topic.env?.data.k200_options;
    if (!k) return '';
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
      {#if read?.sentence}
        <p class="read"><span class="lw"><i class="dot {leanTone(read.lean)}" aria-hidden="true"></i>{read.lean_word}</span>{read.sentence}</p>
      {/if}
      {#if brief}
        <!-- 폰 요약(2026-10-26 폰 문법) = 두 행: 풋/콜 미결제(전 월물) | 비율 · 근월 등가격 | 행사가(콜 IV). 서버 해석 첫 줄은 그 아래 한 문단. -->
        {@const fx = k.expiries.find((e) => e.expiry === k.front_oi?.expiry) ?? k.expiries[0] ?? null}
        {@const first = k.reading?.lines.find((l) => l.text)}
        <PhoneRow
          title="풋/콜 미결제"
          line={k.put_call_oi?.value != null ? '전 월물 합' : (k.put_call_oi?.value_blank_reason ?? k.put_call_oi_blank_reason ?? '비율 없음')}
          value={k.put_call_oi?.value != null ? n2(k.put_call_oi.value) : null}
        />
        {#if fx}
          <PhoneRow
            title="등가격 · {expiryText(fx.expiry)}"
            line={fx.atm_strike == null ? (fx.atm_strike_blank_reason ?? '등가격 없음') : null}
            value={fx.atm_strike != null ? n2(fx.atm_strike) : null}
            note={fx.call_iv != null ? `콜 IV ${n2(fx.call_iv)}` : null}
          />
        {/if}
        {#if first}<p class="one">{first.text}</p>{/if}
      {:else}
      <K200OptionsBlock k={env.data.k200_options} rule={env.data.rules.k200_options ?? null} {compact} layout={compact ? 'stack' : 'brief'}>
        {#snippet aside()}
          {@const rd = env.data.k200_options.reading}
          {#if rd}
            <div class="rd">
              {#each rd.lines as l, i (i)}
                {#if l.text}<p>{l.text}</p>{/if}
              {/each}
            </div>
          {/if}
          {#if pc && pc.points.length >= 2}
            <div class="pc">
              <div class="sub"><span>풋/콜 비율 · 거래량 · {pc.points.length}거래일</span>{#if pc.value !== null}<span class="tnum">{n2(pc.value)}</span>{/if}</div>
              <Sparkline points={pc.points} height={80} label="K200 옵션 풋/콜 거래량 비율 최근 {pc.points.length}점" />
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
  /* 맨 위 해석 한 줄 — 판정 말 앞 점만 색(우호 · 경계), 문장은 줄을 바꾼다. */
  .read {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 10px;
    margin: 0 0 12px;
    font-size: var(--fs-15);
    line-height: 1.45;
    color: var(--ink);
    word-break: keep-all;
  }

  .lw {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-weight: 600;
  }

  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--ink3);
  }

  .dot.ok {
    background: var(--ok);
  }

  .dot.warn {
    background: var(--warn);
  }

  /* 폰 요약의 서버 해석 첫 줄(줄을 바꾼다 — 문장 전부, 나머지 줄은 시트). */
  .one {
    margin: 10px 0 0;
    font-size: var(--fs-14);
    line-height: 1.5;
    color: var(--ink2);
    word-break: keep-all;
    overflow-wrap: anywhere;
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
