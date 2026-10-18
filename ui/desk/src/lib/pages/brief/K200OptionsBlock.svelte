<script lang="ts">
  /**
   * K200 옵션 구획(DESK-1018 §3.5 C5 · §5.6) — 매크로 패널 안. KRX 일별 월물 정규장의 풋/콜(거래량 · 미결제약정) 한 줄 → 월물별 표
   * (등가격 행사가 · 콜/풋 내재변동성 · 최대 미결제 행사가 · 월물 풋/콜) → 출처 "한국거래소 통계정보"(KRX 약관 제10조③ — 이 값을 보이는
   * 화면마다). 계산은 서버(`surface_http/options_chain.rs`) — 화면은 숫자 표기와 배치만, 새 판정 없음. 값이 없으면 "—" + 사유 점.
   */
  import { expiryText, type K200Options, type OptionMaxOi, type OptionRatio } from '../../data/macroPanel';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import { tip } from '../../shell/tooltip.svelte';
  import Mark from '../../widgets/state/Mark.svelte';

  let { k, rule = null }: { k: K200Options; rule?: string | null } = $props();

  const n2 = (v: number) => v.toLocaleString('ko-KR', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
  const strike = (v: number) => v.toLocaleString('ko-KR', { minimumFractionDigits: 1, maximumFractionDigits: 1 });
  const count = (v: number) => v.toLocaleString('ko-KR');
  const ratioTip = (r: OptionRatio, what: string) =>
    `풋 ${what} ${count(r.put)} ÷ 콜 ${what} ${count(r.call)}${r.rows_without_value > 0 ? ` · 값이 빈 행 ${r.rows_without_value}개는 더하지 않음` : ''}`;
  const oiTip = (m: OptionMaxOi) => (m.open_interest === null ? null : `미결제약정 ${count(m.open_interest)}계약`);
  /** 한 줄 요약의 두 비율(거래량 · 미결제약정) — 서버 값 그대로. */
  const ratios = $derived([
    { what: '거래량', r: k.put_call_volume, why: k.put_call_volume_blank_reason },
    { what: '미결제', r: k.put_call_oi, why: k.put_call_oi_blank_reason },
  ]);
  const staleReason = $derived(`${k.session ?? '기준일 없음'} 값 — ${say('macroStaleRule', k.stale_rule, k.stale_rule ?? '판정 규칙 없음')}`);
</script>

<div class="k200">
  <h3 class="st">코스피200 옵션 · 월물</h3>
  {#if k.session === null}
    <p class="dim">{k.session_blank_reason ?? '옵션 일별 행이 아직 없음'}</p>
  {:else}
    <p class="facts">
      <span class="fact" use:tip={k.available_at ? `KRX 응답 수신 ${kstStamp(k.available_at, now.ms)}` : null}>
        <span class="k">기준</span><b class="tnum" class:dim={k.stale === true}>{k.session}</b>
        {#if k.stale}<Mark reason={staleReason} label="K200 옵션 기준일" />{/if}
      </span>
      <span class="fact">
        <span class="k">코스피 200</span>
        {#if k.underlying === null}
          <Mark reason={k.underlying_blank_reason ?? '종가 없음'} tone="muted" label="코스피 200 종가" text="없음" />
        {:else}<b class="tnum">{n2(k.underlying)}</b>{/if}
      </span>
      {#each ratios as { what, r, why } (what)}
        <span class="fact" use:tip={r && r.value !== null ? ratioTip(r, what) : null}>
          <span class="k">풋/콜 {what}</span>
          {#if r === null || r.value === null}
            <Mark reason={r?.value_blank_reason ?? why ?? '비율 없음'} tone="muted" label="풋/콜 {what}" text="없음" />
          {:else}<b class="tnum">{n2(r.value)}</b>{/if}
        </span>
      {/each}
    </p>
    {#if k.expiries.length > 0}
      <div class="rows">
        <table>
          <thead>
            <tr>
              <th scope="col">월물</th>
              <th scope="col" class="r">등가격</th>
              <th scope="col" class="r" use:tip={'내재변동성 — KRX 표기 그대로(단위 문서 없음)'}>콜 IV</th>
              <th scope="col" class="r" use:tip={'내재변동성 — KRX 표기 그대로(단위 문서 없음)'}>풋 IV</th>
              <th scope="col" class="r">최대 미결제 콜</th>
              <th scope="col" class="r">최대 미결제 풋</th>
              <th scope="col" class="r">풋/콜 미결제</th>
            </tr>
          </thead>
          <tbody>
            {#each k.expiries as e (e.expiry)}
              <tr>
                <th scope="row">{expiryText(e.expiry)}</th>
                <td class="r tnum">
                  {#if e.atm_strike === null}<Mark reason={e.atm_strike_blank_reason ?? '등가격 없음'} tone="muted" label="등가격 행사가" text="—" />{:else}{strike(e.atm_strike)}{/if}
                </td>
                <td class="r tnum">
                  {#if e.call_iv === null}<Mark reason={e.call_iv_blank_reason ?? '값 없음'} tone="muted" label="콜 IV" text="—" />{:else}{n2(e.call_iv)}{/if}
                </td>
                <td class="r tnum">
                  {#if e.put_iv === null}<Mark reason={e.put_iv_blank_reason ?? '값 없음'} tone="muted" label="풋 IV" text="—" />{:else}{n2(e.put_iv)}{/if}
                </td>
                {#each [e.max_oi_call, e.max_oi_put] as m, i (i)}
                  <td class="r tnum" use:tip={oiTip(m)}>
                    {#if m.strike === null}<Mark reason={m.strike_blank_reason ?? '미결제 없음'} tone="muted" label="최대 미결제 행사가" text="—" />{:else}{strike(m.strike)}{/if}
                  </td>
                {/each}
                <td class="r tnum" use:tip={e.put_call_oi.value === null ? null : ratioTip(e.put_call_oi, '미결제')}>
                  {#if e.put_call_oi.value === null}<Mark reason={e.put_call_oi.value_blank_reason ?? '비율 없음'} tone="muted" label="풋/콜 미결제" text="—" />{:else}{n2(e.put_call_oi.value)}{/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  {/if}
  <p class="note" use:tip={rule}>{k.attribution} · KRX 일별 월물 정규장(위클리·야간 제외)</p>
  {#if k.skipped_month}<p class="note warn">{k.skipped_month}</p>{/if}
</div>

<style>
  .k200 {
    margin-top: var(--sp-16);
  }
  .st {
    font-size: var(--fs-13);
    color: var(--ink2);
    margin: 0 0 var(--sp-4);
    font-weight: 600;
  }
  .facts {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-4) var(--sp-16);
    margin: 0 0 var(--sp-8);
    font-size: var(--fs-13);
  }
  .fact {
    display: inline-flex;
    gap: var(--sp-4);
    align-items: baseline;
  }
  .k,
  .note,
  .dim {
    color: var(--ink3);
    font-size: var(--fs-12);
  }
  .rows {
    overflow-x: auto;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-13);
  }
  tr {
    border-bottom: 1px solid var(--line);
  }
  th {
    text-align: left;
    font-weight: 400;
    padding: 3px var(--sp-8) 3px 0;
    white-space: nowrap;
  }
  thead th {
    color: var(--ink3);
    font-size: var(--fs-12);
  }
  td {
    padding: 3px var(--sp-4);
    white-space: nowrap;
  }
  .r {
    text-align: right;
  }
  .note {
    margin: var(--sp-4) 0 0;
  }

  .note.warn {
    color: var(--warn);
  }
</style>
