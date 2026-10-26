<script lang="ts">
  /**
   * 희석 · 오버행(2026-10-14 개편 — 옛 수급·가격 탭의 지분·자본거래 뒷부분) — 유상증자·메자닌(전환사채·신주인수권부사채·교환사채, 리픽싱 표지),
   * 주당이익 희석(미장 SEC 집계). 값은 서버 `flow.governance` 그대로. 미전환 잔액·현 전환가·리픽싱 하한·전환 가능일·보호예수 해제 일정은
   * 리포트 묶음에만 있다(백엔드 공백 G15 — 리포트 밖 조회 모델) — 리포트가 있으면 아래 리포트 줄의 표로 보인다.
   * 폰(≤ 760px, 2026-10-26): 한 건 = 한 행(`PhoneRow` — 종류 | 주식 수 · 희석률, 회색 줄 = 날짜 · 방식 · 리픽싱, 작은 줄 = 발행주식 대비).
   */
  import type { FlowBody } from '../../../data/instrument';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import { viewport } from '../../../shell/viewport.svelte';
  import SourceNote from '../SourceNote.svelte';
  import { field, kstShort, numberText } from '../view';

  let { body }: { body: FlowBody } = $props();

  const gov = $derived(body.governance.value && typeof body.governance.value === 'object' ? (body.governance.value as Record<string, unknown>) : null);
  const rows = (k: string): Record<string, unknown>[] => (Array.isArray(gov?.[k]) ? (gov[k] as unknown[]).filter((r): r is Record<string, unknown> => typeof r === 'object' && r !== null) : []);
  const KIND: Record<string, string> = { DISPOSAL: '처분', ACQUISITION: '취득', RIGHTS_OFFERING: '유상증자', CONVERTIBLE_BOND: '전환사채', BOND_WITH_WARRANT: '신주인수권부사채', EXCHANGEABLE_BOND: '교환사채' };
  const dilution = $derived(rows('dilution_events'));
  const dilutionProxies = $derived(rows('dilution_proxies'));

  const phone = $derived(viewport.narrow);
  const str = (v: unknown): string | null => (v === null || v === undefined || v === '' ? null : String(v));
  const join = (...xs: (string | null | false)[]) => xs.filter((x): x is string => !!x).join(' · ') || null;
</script>

{#if gov && (dilution.length || dilutionProxies.length)}
  {#if dilution.length}
    <h3>희석(증자·메자닌)</h3>
    {#if phone}
      <div class="plist">
        {#each dilution as t, i (i)}
          <PhoneRow
            title={KIND[String(field(t, 'kind'))] ?? str(field(t, 'kind')) ?? '—'}
            line={join(str(field(t, 'filed_date')), str(field(t, 'issue_method')), field(t, 'refix') === true && '리픽싱')}
            value={typeof field(t, 'new_shares') === 'number' ? `${numberText(field(t, 'new_shares'))}주` : '—'}
            note={typeof field(t, 'shares_vs_total_pct') === 'number' ? `발행주식 대비 ${(field(t, 'shares_vs_total_pct') as number).toFixed(1)}%` : null}
          />
        {/each}
      </div>
    {:else}
    <ul class="ln">
      {#each dilution as t, i (i)}
        <li>
          <span class="d tnum">{field(t, 'filed_date') ?? '—'}</span>
          <span class="who">{KIND[String(field(t, 'kind'))] ?? field(t, 'kind')}{#if field(t, 'issue_method')} <span class="dim">{field(t, 'issue_method')}</span>{/if}</span>
          <b class="tnum">{typeof field(t, 'new_shares') === 'number' ? `${numberText(field(t, 'new_shares'))}주` : '—'}</b>
          {#if typeof field(t, 'shares_vs_total_pct') === 'number'}<span class="tnum dim">발행주식 대비 {(field(t, 'shares_vs_total_pct') as number).toFixed(1)}%</span>{/if}
          {#if field(t, 'refix') === true}<span class="warn">리픽싱</span>{/if}
        </li>
      {/each}
    </ul>
    {/if}
  {/if}
  {#if dilutionProxies.length}
    <h3>주당이익 희석</h3>
    {#if phone}
      <div class="plist">
        {#each dilutionProxies.slice(0, 8) as t, i (i)}
          <PhoneRow
            title={`${str(field(t, 'period_start')) ?? '—'} ~ ${str(field(t, 'period_end')) ?? '—'}`}
            line={join(typeof field(t, 'incremental_dilutive_shares') === 'number' && `희석 주식 ${numberText(field(t, 'incremental_dilutive_shares'))}주`, `제출 ${str(field(t, 'filed_date')) ?? '—'}`)}
            value={typeof field(t, 'dilution_pct') === 'number' ? `${(field(t, 'dilution_pct') as number).toFixed(2)}%` : '—'}
          />
        {/each}
      </div>
    {:else}
    <ul class="ln">
      {#each dilutionProxies.slice(0, 8) as t, i (i)}
        <li>
          <span class="d tnum">{field(t, 'period_start') ?? '—'} ~ {field(t, 'period_end') ?? '—'}</span>
          <b class="tnum">{typeof field(t, 'dilution_pct') === 'number' ? `${(field(t, 'dilution_pct') as number).toFixed(2)}%` : '—'}</b>
          {#if typeof field(t, 'incremental_dilutive_shares') === 'number'}<span class="tnum dim">희석 주식 {numberText(field(t, 'incremental_dilutive_shares'))}주</span>{/if}
          <span class="dim">제출 {field(t, 'filed_date') ?? '—'}</span>
        </li>
      {/each}
    </ul>
    {/if}
    {#if dilutionProxies.length > 8}<p class="dim">외 {dilutionProxies.length - 8}건</p>{/if}
  {/if}
  <p class="dim">
    <SourceNote
      lines={[
        body.governance.as_of ? `기준 ${kstShort(body.governance.as_of)}` : null,
        typeof gov.window_start === 'string' ? `조회 ${gov.window_start} ~ ${gov.window_end ?? '—'}` : null,
        Array.isArray(gov.sources) ? `원천 ${(gov.sources as string[]).join(', ')}` : null,
      ]}
    />
  </p>
{:else}
  <p class="dim">조회 기간 안 희석 공시 없음{gov && typeof gov.window_start === 'string' ? `(${gov.window_start} ~ ${gov.window_end ?? '—'})` : ''}{body.governance.blank_reason ? ` — ${body.governance.blank_reason}` : ''}</p>
{/if}

<style>
  h3 {
    margin-top: 10px;
    font-size: var(--fs-13);
    font-weight: 500;
    color: var(--ink2);
  }

  .ln {
    display: grid;
  }

  .ln li {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 2px 10px;
    padding: 5px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .d {
    color: var(--ink3);
    font-size: var(--fs-12);
  }

  .dim {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .who .dim {
    margin-left: 4px;
  }

  .warn {
    font-size: var(--fs-12);
    color: var(--ink);
  }

  .plist {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    border-top: 1px solid var(--line);
  }

  @media (max-width: 760px) {
    h3 {
      margin-top: 18px;
      font-size: 16px;
      font-weight: 600;
      color: var(--ink);
    }

    .dim {
      font-size: 13px;
    }
  }
</style>
