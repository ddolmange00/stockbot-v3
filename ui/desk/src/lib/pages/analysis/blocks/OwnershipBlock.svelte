<script lang="ts">
  /**
   * 주주환원 · 지배구조(2026-10-14 개편 — 옛 수급·가격 탭의 지분·자본거래 앞부분) — 주요 주주 신고 · 임원·주요주주 거래 · 자사주 · 자사주 매입
   * 실적(미장 SEC 집계). 행마다 읽는 한 줄 — 원천 접수 번호·보고서 규칙 칸은 출처 표지. 값은 서버 `flow.governance` 그대로.
   * 관계·섹터 탭에 있던 주요 주주 원문 표는 같은 공시라 지웠다(정본 한 곳 — 원문 열은 근거 절의 원천 값).
   * 폰(≤ 760px, 2026-10-26 — 한 줄에 대여섯 값이 두 줄로 접히던 것): 신고 · 거래 한 건 = 한 행(`PhoneRow` — 이름 | 큰 숫자 하나,
   * 회색 줄 = 날짜 · 사유, 작은 줄 = 보조 숫자). 같은 값을 다 싣는다(빠진 칸 없음).
   */
  import type { FlowBody } from '../../../data/instrument';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import { viewport } from '../../../shell/viewport.svelte';
  import SourceNote from '../SourceNote.svelte';
  import { field, kstShort, numberText } from '../view';

  let { body }: { body: FlowBody } = $props();

  const gov = $derived(body.governance.value && typeof body.governance.value === 'object' ? (body.governance.value as Record<string, unknown>) : null);
  const rows = (k: string): Record<string, unknown>[] => (Array.isArray(gov?.[k]) ? (gov[k] as unknown[]).filter((r): r is Record<string, unknown> => typeof r === 'object' && r !== null) : []);
  const usd = (v: unknown) => (typeof v === 'number' ? (v >= 1e8 ? `${(v / 1e8).toFixed(1)}억 달러` : `${numberText(v)}달러`) : null);
  const signed = (v: unknown) => (typeof v === 'number' ? `${v > 0 ? '+' : v < 0 ? '−' : ''}${numberText(Math.abs(v))}` : '—');
  const KIND: Record<string, string> = { DISPOSAL: '처분', ACQUISITION: '취득', RIGHTS_OFFERING: '유상증자', CONVERTIBLE_BOND: '전환사채', BOND_WITH_WARRANT: '신주인수권부사채', EXCHANGEABLE_BOND: '교환사채' };
  const holders = $derived(rows('major_holders'));
  const insiders = $derived(rows('insider_trades'));
  const treasury = $derived(rows('treasury_events'));
  const repurchases = $derived(rows('repurchase_periods'));

  const phone = $derived(viewport.narrow);
  const str = (v: unknown): string | null => (v === null || v === undefined || v === '' ? null : String(v));
  const join = (...xs: (string | null)[]) => xs.filter((x): x is string => !!x).join(' · ') || null;
  const shares = (v: unknown) => (typeof v === 'number' ? `${numberText(v)}주` : null);
  const tone = (v: unknown): 'up' | 'down' | null => (Number(v) > 0 ? 'up' : Number(v) < 0 ? 'down' : null);
  /** 공시 사유 원문의 줄바꿈 · 머리 줄표("- 보유주식수 변동 - 계약의 변경")를 한 줄 " · " 로(글은 그대로). */
  const reasonLine = (v: unknown): string | null =>
    str(v)
      ?.split(/\r?\n|\s-\s/)
      .map((x) => x.replace(/^\s*-\s*/, '').trim())
      .filter(Boolean)
      .join(' · ') || null;
</script>

{#snippet phoneList(kind: 'holders' | 'insiders' | 'treasury' | 'repurchases', list: Record<string, unknown>[])}
  <div class="plist">
    {#each list.slice(0, 8) as h, i (i)}
      {#if kind === 'holders'}
        {@const line = join(str(field(h, 'filed_date')), reasonLine(field(h, 'reason')))}
        <!-- 사유가 한 줄을 넘으면 말줄임 — 전문은 그 행 툴팁(누르면 열림). -->
        <div use:tip={line}>
          <PhoneRow
            title={str(field(h, 'reporter')) ?? '—'}
            {line}
            value={typeof field(h, 'holding_pct') === 'number' ? `${field(h, 'holding_pct')}%` : '—'}
            note={join(typeof field(h, 'holding_pct_change') === 'number' ? `${signed(field(h, 'holding_pct_change'))}%p` : null, shares(field(h, 'shares')))}
          />
        </div>
      {:else if kind === 'insiders'}
        <!-- 직함은 이름 옆이 아니라 회색 줄 끝에(긴 직함이 이름을 말줄임으로 밀던 것) — 전문은 행 툴팁. -->
        {@const line = join(str(field(h, 'filed_date')), typeof field(h, 'shares_after') === 'number' ? `보유 ${numberText(field(h, 'shares_after'))}주` : null, str(field(h, 'officer_role'))?.replace(/\n/g, ' ') ?? null)}
        <div use:tip={line}>
          <PhoneRow title={str(field(h, 'reporter')) ?? '—'} {line} value={`${signed(field(h, 'shares_change'))}주`} valueTone={tone(field(h, 'shares_change'))} />
        </div>
      {:else if kind === 'treasury'}
        {@const line = join(str(field(h, 'filed_date')), reasonLine(field(h, 'purpose')))}
        <div use:tip={line}>
          <PhoneRow title={KIND[String(field(h, 'kind'))] ?? str(field(h, 'kind')) ?? '—'} {line} value={shares(field(h, 'common_shares')) ?? '—'} />
        </div>
      {:else}
        <PhoneRow
          title={`${str(field(h, 'period_start')) ?? '—'} ~ ${str(field(h, 'period_end')) ?? '—'}`}
          line={`제출 ${str(field(h, 'filed_date')) ?? '—'}`}
          value={usd(field(h, 'amount')) ?? shares(field(h, 'shares')) ?? '—'}
          note={usd(field(h, 'amount')) ? shares(field(h, 'shares')) : null}
        />
      {/if}
    {/each}
  </div>
{/snippet}

{#if gov && (holders.length || insiders.length || treasury.length || repurchases.length)}
  {#if holders.length}
    <h3>주요 주주 신고</h3>
    {#if phone}{@render phoneList('holders', holders)}{:else}
    <ul class="ln">
      {#each holders.slice(0, 8) as h, i (i)}
        <li>
          <span class="d tnum">{field(h, 'filed_date') ?? '—'}</span>
          <span class="who">{field(h, 'reporter') ?? '—'}</span>
          <b class="tnum">{typeof field(h, 'holding_pct') === 'number' ? `${field(h, 'holding_pct')}%` : '—'}</b>
          {#if typeof field(h, 'holding_pct_change') === 'number'}<span class="tnum dim">({signed(field(h, 'holding_pct_change'))}%p)</span>{/if}
          <span class="tnum dim">{typeof field(h, 'shares') === 'number' ? `${numberText(field(h, 'shares'))}주` : ''}</span>
          {#if field(h, 'reason')}<span class="dim">{field(h, 'reason')}</span>{/if}
        </li>
      {/each}
    </ul>
    {/if}
    {#if holders.length > 8}<p class="dim">외 {holders.length - 8}건</p>{/if}
  {/if}
  {#if insiders.length}
    <h3>임원·주요주주 거래</h3>
    {#if phone}{@render phoneList('insiders', insiders)}{:else}
    <ul class="ln">
      {#each insiders.slice(0, 8) as t, i (i)}
        <li>
          <span class="d tnum">{field(t, 'filed_date') ?? '—'}</span>
          <span class="who">{field(t, 'reporter') ?? '—'}{#if field(t, 'officer_role')} <span class="dim">{String(field(t, 'officer_role')).replace(/\n/g, ' ')}</span>{/if}</span>
          <b class="tnum" class:up={Number(field(t, 'shares_change')) > 0} class:down={Number(field(t, 'shares_change')) < 0}>{signed(field(t, 'shares_change'))}주</b>
          {#if typeof field(t, 'shares_after') === 'number'}<span class="tnum dim">보유 {numberText(field(t, 'shares_after'))}주</span>{/if}
        </li>
      {/each}
    </ul>
    {/if}
    {#if insiders.length > 8}<p class="dim">외 {insiders.length - 8}건</p>{/if}
  {/if}
  {#if treasury.length}
    <h3>자사주</h3>
    {#if phone}{@render phoneList('treasury', treasury)}{:else}
    <ul class="ln">
      {#each treasury.slice(0, 8) as t, i (i)}
        <li>
          <span class="d tnum">{field(t, 'filed_date') ?? '—'}</span>
          <span class="who">{KIND[String(field(t, 'kind'))] ?? field(t, 'kind')}</span>
          <b class="tnum">{typeof field(t, 'common_shares') === 'number' ? `${numberText(field(t, 'common_shares'))}주` : '—'}</b>
          {#if field(t, 'purpose')}<span class="dim">{field(t, 'purpose')}</span>{/if}
        </li>
      {/each}
    </ul>
    {/if}
    {#if treasury.length > 8}<p class="dim">외 {treasury.length - 8}건</p>{/if}
  {/if}
  {#if repurchases.length}
    <h3>자사주 매입 실적</h3>
    {#if phone}{@render phoneList('repurchases', repurchases)}{:else}
    <ul class="ln">
      {#each repurchases.slice(0, 8) as t, i (i)}
        <li>
          <span class="d tnum">{field(t, 'period_start') ?? '—'} ~ {field(t, 'period_end') ?? '—'}</span>
          <b class="tnum">{usd(field(t, 'amount')) ?? (typeof field(t, 'shares') === 'number' ? `${numberText(field(t, 'shares'))}주` : '—')}</b>
          {#if usd(field(t, 'amount')) && typeof field(t, 'shares') === 'number'}<span class="tnum dim">{numberText(field(t, 'shares'))}주</span>{/if}
          <span class="dim">제출 {field(t, 'filed_date') ?? '—'}</span>
        </li>
      {/each}
    </ul>
    {/if}
    {#if repurchases.length > 8}<p class="dim">외 {repurchases.length - 8}건</p>{/if}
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
  <p class="dim">지분·자본거래 공시 없음{body.governance.blank_reason ? ` — ${body.governance.blank_reason}` : ''}</p>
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

  .up {
    color: var(--up);
  }

  .down {
    color: var(--down);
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
