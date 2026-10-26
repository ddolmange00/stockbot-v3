<script lang="ts">
  /**
   * K 시장 방향 · 근거(v2 장전 · 장마감, V2BriefPre) — 방향을 단정하지 않고 근거 값만 한 표에(정민님 "근거 지표와 함께, 단정 금지").
   * 국장 = 야간선물 · 장전 동시호가 예상 · 밤사이 SPY · QQQ · VIX · VKOSPI · K200 옵션 풋/콜(미결제 · 거래량) · 최대 미결제 행사가 ·
   * 근월 등가격 IV, 미장 = SPY · QQQ · DIA · VIX · 미 10년물 · 달러(Fed H.10 broad — DXY 아님). 값 · 등락 · 기준은 서버 그대로
   * (ui.index_strip.v1 · ui.market_context.v1 · ui.macro_panel.v1). 시안의 '판정(우호 · 중립 · 경계)'과 러너 시장 국면은 백엔드
   * 계약이 없어 열을 두지 않고 원인 한 줄(화면이 판정을 만들면 규칙 위반).
   */
  import { desk } from '../../../data/client.svelte';
  import type { IndexItem } from '../../../data/contracts';
  import { changeShown } from '../../../data/contracts';
  import { cellsById, expiryText } from '../../../data/macroPanel';
  import { krPreopen, lakeIndexOf } from '../../../data/market_context';
  import { level, pct } from '../../../format';
  import type { BriefMarket } from '../../../router.svelte';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import { viewport } from '../../../shell/viewport.svelte';
  import { V2_ZONES } from '../board';
  import TextRow from '../../../widgets/TextRow.svelte';
  import type { BriefPhase } from '../phase';
  import Zone from '../Zone.svelte';

  let { market, phase }: { market: BriefMarket; phase: BriefPhase } = $props();

  interface Ev {
    k: string;
    v: string;
    chg: number | null;
    note: string;
  }

  const strip = $derived(desk.indexStrip.env?.data.items ?? []);
  const mc = $derived(desk.marketContext.env?.data ?? null);
  const macro = $derived(desk.macroPanel.env?.data ?? null);
  const item = (key: string) => strip.find((i) => i.key === key) ?? null;
  const n2 = (v: number) => v.toLocaleString('ko-KR', { minimumFractionDigits: 2, maximumFractionDigits: 2 });

  function fromStrip(it: IndexItem | null, k: string, missing: string): Ev {
    if (!it || it.value === null) return { k, v: '—', chg: null, note: it?.blank_reason ?? missing };
    const shown = changeShown(it) && it.change_pct !== null;
    const when = it.trade_date ? `${it.trade_date} 종가` : it.as_of ? '실시간' : '';
    return { k: it.label || k, v: level(it.value), chg: shown ? it.change_pct : null, note: [shown ? pct(it.change_pct as number) : '등락 기준 없음', it.change_basis, when].filter(Boolean).join(' · ') };
  }

  const rows = $derived.by((): Ev[] => {
    const out: Ev[] = [];
    if (market === 'KR') {
      if (phase === 'pre') out.push(fromStrip(item('KR_NIGHT_FUTURES'), 'K200 야간선물', '야간선물 값 없음'));
      if (mc && phase === 'pre') {
        const pre = krPreopen(mc, 'kospi');
        if (pre && pre.change.value !== null) out.push({ k: 'KOSPI 장전 예상', v: pct(pre.change.value), chg: pre.change.value, note: `예상 상승 ${pre.adv ?? '—'} · 하락 ${pre.dec ?? '—'}` });
      }
      out.push(fromStrip(item('US_SPY'), 'SPY', 'SPY 값 없음'), fromStrip(item('US_QQQ'), 'QQQ', 'QQQ 값 없음'), fromStrip(item('VIX'), 'VIX', 'VIX 값 없음'));
      const vk = mc ? lakeIndexOf(mc, 'vkospi') : null;
      if (vk && vk.value.value !== null) out.push({ k: 'VKOSPI', v: n2(vk.value.value), chg: vk.change?.value ?? null, note: vk.change?.value != null ? pct(vk.change.value) : vk.basis === 'daily' ? '일별 종가' : '실시간' });
      const k = macro?.k200_options ?? null;
      if (k) {
        const oi = k.put_call_oi;
        const vol = k.put_call_volume;
        out.push({ k: 'K200 옵션 풋/콜 · 미결제', v: oi?.value != null ? n2(oi.value) : '—', chg: null, note: oi?.value != null ? `${k.session ?? ''} 확정 · 풋 ${oi.put.toLocaleString('ko-KR')} ÷ 콜 ${oi.call.toLocaleString('ko-KR')}` : (oi?.value_blank_reason ?? k.put_call_oi_blank_reason ?? '비율 없음') });
        out.push({ k: 'K200 옵션 풋/콜 · 거래량', v: vol?.value != null ? n2(vol.value) : '—', chg: null, note: vol?.value != null ? `${k.session ?? ''} 확정` : (vol?.value_blank_reason ?? k.put_call_volume_blank_reason ?? '비율 없음') });
        const e = k.expiries[0];
        if (e) {
          const c = e.max_oi_call.strike;
          const p = e.max_oi_put.strike;
          out.push({ k: `최대 미결제 행사가 · ${expiryText(e.expiry)}`, v: `콜 ${c ?? '—'} · 풋 ${p ?? '—'}`, chg: null, note: k.underlying !== null ? `기초 ${n2(k.underlying)}` : (k.underlying_blank_reason ?? '기초 종가 없음') });
          out.push({ k: `등가격 IV · ${expiryText(e.expiry)}`, v: `콜 ${e.call_iv !== null ? n2(e.call_iv) : '—'} · 풋 ${e.put_iv !== null ? n2(e.put_iv) : '—'}`, chg: null, note: e.atm_strike !== null ? `등가격 ${e.atm_strike}` : (e.atm_strike_blank_reason ?? '') });
        }
      }
    } else {
      out.push(fromStrip(item('US_SPY'), 'SPY', 'SPY 값 없음'), fromStrip(item('US_QQQ'), 'QQQ', 'QQQ 값 없음'), fromStrip(item('US_DIA'), 'DIA', 'DIA 값 없음'), fromStrip(item('VIX'), 'VIX', 'VIX 값 없음'));
      const cells = macro ? cellsById(macro) : null;
      const t10 = cells?.get('us_rate_ust_10y');
      if (t10) out.push({ k: '미 10년물', v: t10.value !== null ? `${t10.value.toFixed(2)}%` : '—', chg: null, note: t10.change !== null ? `${t10.change > 0 ? '+' : ''}${(t10.change * 100).toFixed(0)}bp · ${t10.date ?? ''}` : (t10.value_blank_reason ?? t10.change_blank_reason ?? '') });
      const usd = cells?.get('us_macro_usd_broad');
      if (usd) out.push({ k: '달러 · Fed H.10 broad', v: usd.value !== null ? n2(usd.value) : '—', chg: usd.change_pct, note: `${usd.change_pct !== null ? pct(usd.change_pct) : '—'} · 주간 발표 ${usd.date ?? ''}` });
    }
    // 값 없는 근거 줄(이름만 있고 값이 "—")은 세우지 않는다(2026-10-26 — 이름 + 사유 문장 줄 금지).
    return out.filter((e) => e.v !== '—' && e.v !== '콜 — · 풋 —');
  });
  /** 폰 행의 값 색 = 서버 등락의 부호(등락이 없는 값은 색 없음). */
  const toneOf = (e: Ev): 'up' | 'down' | null => (e.chg !== null && e.chg > 0 ? 'up' : e.chg !== null && e.chg < 0 ? 'down' : null);
  // 머리 = 근거 수만("값만(판정 없음)" 같은 개발 안내는 툴팁 — 2026-10-26 정민님 폰 점검).
  const meta = $derived(desk.indexStrip.env ? { tone: 'muted' as const, text: `근거 ${rows.length}`, tip: '지수 띠 · 시장 맥락 · 매크로 패널의 서버 값 · 방향 판정 없이 근거 값만' } : '');
</script>

<!-- 폰 메인 = 근거 앞 세 행(이름 | 값 · 등락 — 2026-10-26 폰 문법), 전체 근거는 [전체 보기] 시트에 행마다 기준 한 줄과 함께. -->
<Zone id="K" title={phase === 'close' ? '내일 방향 · 근거' : V2_ZONES.K.title} {meta}>
  {#snippet body(brief)}
  {#if brief}
    {#each rows.slice(0, 3) as e (e.k)}
      <PhoneRow title={e.k} value={e.v} valueTone={toneOf(e)} note={e.chg !== null ? pct(e.chg) : null} />
    {/each}
  {:else if viewport.narrow}
    <!-- 시트 = 근거 전부 · 행마다 변화 · 기준 한 줄(줄을 바꾼다 — 자르지 않음). -->
    {#each rows as e (e.k)}
      <TextRow title={e.k} line={e.note} value={e.v} valueTone={toneOf(e)} />
    {/each}
  {:else}
  <div class="tv-ox">
    <table class="tv-tb m-stack">
      <thead><tr><th>근거</th><th class="r">값</th><th>변화 · 기준</th></tr></thead>
      <tbody>
        {#each rows as e (e.k)}
          <tr>
            <td>{e.k}</td>
            <td class="r" data-l="값" class:up={e.chg !== null && e.chg > 0} class:down={e.chg !== null && e.chg < 0}>{e.v}</td>
            <td class="tv-sub wrap">{e.note}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
  {/if}
  {/snippet}
</Zone>
