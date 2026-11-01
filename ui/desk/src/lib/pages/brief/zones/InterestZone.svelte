<script lang="ts">
  /**
   * M 관심종목 현황(v2 장전 · 장마감, V2BriefPre) — 정민님 관심 목록(`ui.lists.v1` interest — C10 원장 순서) 축약판:
   * 현재가 · 등락률(서버 — 직전 완료 종가 대비) · 가장 새 공시 · 뉴스 한 줄 · 다음 일정 · 셋업 현황(봇 좌표 `on[]` + 같은 종목의
   * 후보 · 워치 행이 있으면 그 셋업 · 진입 상태 · E까지 ATR). 값은 서버 것 그대로, 화면은 종목으로 행을 잇기만 한다.
   * 편집 · 빼기는 종목 › 관심종목.
   * 2026-10-26 정민님 폰 점검: 넣은 관심 종목이 0 이면 구획째 서지 않는다(서버 원장 안내 문장 "기록 파일은 첫 넣기 때 생김"을 화면에
   * 올리지 않는다). 목록을 받기 전에도 그리지 않는다 — 받지 못함 · 읽지 못함만 짧게.
   * 2026-11-01 시안 A(DESK-1101 §5-10): PC 오늘 = 요약 두 줄 + 남은 수, 전부는 종목 › 관심종목(정본).
   */
  import type { InterestRow, ListRow, ListsEnvelope } from '../../../data/lists';
  import { kstStamp, pct } from '../../../format';
  import { say } from '../../../glossary';
  import { analysisPath } from '../../../nav';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { router } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import { priceText } from '../../analysis/view';
  import { viewport } from '../../../shell/viewport.svelte';
  import TextRow from '../../../widgets/TextRow.svelte';
  import { V2_ZONES } from '../board';
  import Zone from '../Zone.svelte';

  let { market, env, error }: { market: BriefMarket; env: ListsEnvelope | null; error: string | null } = $props();

  const d = $derived(env?.data ?? null);
  const items = $derived(d?.interest.items ?? []);
  const ON_LABEL: Readonly<Record<string, string>> = { WATCH: '워치', CANDIDATE: '후보', HELD: '보유' };
  /** 종목 → 봇 목록 행(후보 먼저, 그다음 워치). */
  const botRow = $derived.by(() => {
    const m = new Map<string, ListRow>();
    for (const r of [...(d?.watch.items ?? []), ...(d?.candidate.items ?? [])]) if (r.symbol) m.set(r.symbol, r);
    return m;
  });
  const meta = $derived(
    d === null
      ? error
        ? { tone: 'warn' as const, text: '목록을 받지 못함', tip: error }
        : ''
      : { tone: 'muted' as const, text: `${items.length}종목`, tip: `관심 원장 순서 · 시세는 서버(KIS 종목 시세 스윕 · 러너 기준가)${d.as_of ? ` · 목록 ${kstStamp(d.as_of, now.minute)}` : ''}` },
  );
  /** 그릴 것이 있을 때만 구획을 세운다 — 관심 종목 행 · 받지 못함 · 읽지 못함. */
  const visible = $derived(d === null ? error !== null : d.interest.ledger.status === 'UNREADABLE' || d.interest.items === null || items.length > 0);
  const KIND: Readonly<Record<string, string>> = { DISCLOSURE: '공시', NEWS: '뉴스', FILING: '공시' };
  /** PC 오늘 = 요약 두 줄(DESK-1101 §5-10 — 관심 정본은 종목 › 관심종목). */
  const PC_ROWS = 2;

  /** 폰에서 그릴 목록이 없음(받지 못함 · 기록 못 읽음 · 목록 못 읽음) — 요약 · [전체 보기] 대신 짧은 한 줄. */
  const phoneGap = $derived(viewport.narrow && (d === null || d.interest.ledger.status === 'UNREADABLE' || d.interest.items === null));
  /** 폰 회색 줄의 봇 목록 상태 — 표 "셋업 현황" 칸과 같은 값(목록 · 셋업 · 진입 상태 · E까지 ATR), 값은 서버 그대로. */
  function botLine(r: InterestRow): string {
    if (r.on === null) return '봇 목록을 읽지 못함';
    if (r.on.length === 0) return '봇 목록 밖';
    const b = botRow.get(r.symbol);
    const parts = [r.on.map((o) => ON_LABEL[o] ?? o).join(' · ')];
    if (b) {
      if (b.playbook) parts.push(say('playbook', b.playbook, b.playbook));
      parts.push(say('entryState', b.entry_state, b.entry_state));
      if (b.arm_distance_atr_ppm !== null) parts.push(`진입선까지 ${(b.arm_distance_atr_ppm / 1_000_000).toFixed(2)} ATR`);
    }
    return parts.join(' · ');
  }
</script>

{#snippet listBody(brief: boolean)}
  {#if viewport.narrow}
    <!-- 폰(2026-10-26 폰 문법): 요약 = 5종목(이름 | 현재가 · 등락률, 회색 줄 = 봇 목록 상태), 시트 = 전부 · 회색 줄에 봇 상태 · 최신
         공시 · 뉴스 · 다음 일정까지(줄을 바꾼다). 행 → 종목분석. 받지 못함 · 읽지 못함은 아래 Zone 몸통(전체 보기 없이). -->
    {#if d !== null && d.interest.items !== null}
      {#each brief ? items.slice(0, 5) : items as r (r.symbol)}
        {@const ch = r.quote?.change_pct ?? null}
        {@const tone = ch !== null && ch > 0 ? 'up' : ch !== null && ch < 0 ? 'down' : null}
        {#if brief}
          <PhoneRow title={r.name ?? r.symbol} line={botLine(r)} value={r.quote ? priceText(r.quote.price) : null} valueTone={tone} note={ch === null ? null : pct(ch)} onopen={() => router.navigate(analysisPath(market, r.symbol))} />
        {:else}
          <TextRow
            title={r.name ?? r.symbol}
            line={[botLine(r), r.latest_news ? `${KIND[r.latest_news.kind] ?? '소식'} · ${r.latest_news.title}` : null, r.next_event ? `다음 일정 ${r.next_event.date} ${say('calendarKind', r.next_event.kind, r.next_event.title ?? r.next_event.kind)}` : null].filter(Boolean).join(' · ')}
            value={r.quote ? priceText(r.quote.price) : null}
            valueTone={tone}
            aside={ch === null ? null : pct(ch)}
            onopen={() => router.navigate(analysisPath(market, r.symbol))}
          />
        {/if}
      {/each}
    {/if}
  {:else if d === null}
    <p class="tv-gap"><span class="tv-tag">받지 못함</span><span>관심 목록 — {error}</span></p>
  {:else if d.interest.ledger.status === 'UNREADABLE'}
    <p class="tv-gap"><span class="tv-tag">읽지 못함</span><span>관심 기록 — {d.interest.ledger.blank_reason ?? '읽지 못함'}</span></p>
  {:else if d.interest.items === null}
    <p class="tv-gap"><span class="tv-tag">받지 못함</span><span>{d.interest.items_blank_reason ?? '관심 목록을 읽지 못함'}</span></p>
  {:else}
    <div class="tv-ox">
      <table class="tv-tb m-stack" style="min-width: 860px">
        <thead><tr><th>종목</th><th class="r">현재가</th><th class="r">등락률</th><th>최신 공시 · 뉴스</th><th>다음 일정</th><th>셋업 현황</th></tr></thead>
        <tbody>
          {#each items.slice(0, PC_ROWS) as r (r.symbol)}
            {@const b = botRow.get(r.symbol)}
            {@const ch = r.quote?.change_pct ?? null}
            <tr>
              <td><button type="button" class="link" onclick={() => router.navigate(analysisPath(market, r.symbol))}>{r.name ?? r.symbol}</button></td>
              <td class="r" use:tip={r.quote ? `${r.quote.source}${r.quote.as_of ? ` · ${kstStamp(r.quote.as_of, now.minute)}` : ''}` : (r.why.quote ?? null)}>{r.quote ? priceText(r.quote.price) : '—'}</td>
              <td class="r" class:up={ch !== null && ch > 0} class:down={ch !== null && ch < 0} use:tip={ch === null ? (r.quote?.change_pct_blank_reason ?? r.why.quote ?? null) : null}>{ch === null ? '—' : pct(ch)}</td>
              <td class="wrap" style="min-width: 200px">
                {#if r.latest_news}
                  <span class="tv-tag">{KIND[r.latest_news.kind] ?? r.latest_news.kind}</span>
                  <span class="nx" use:tip={kstStamp(r.latest_news.at, now.minute)}>{r.latest_news.title}</span>
                {:else}
                  <span class="tv-mut" use:tip={r.why.latest_news ?? null}>최근 없음</span>
                {/if}
              </td>
              <td class="tv-sub" data-l="다음 일정" use:tip={r.why.next_event ?? null}>{r.next_event ? `${r.next_event.date} ${say('calendarKind', r.next_event.kind, r.next_event.title ?? r.next_event.kind)}` : '—'}</td>
              <td class="wrap" style="min-width: 220px">
                {#if r.on === null}
                  <span class="tv-mut" use:tip={r.why.on ?? null}>봇 목록을 읽지 못함</span>
                {:else if r.on.length === 0}
                  <span class="tv-mut">봇 목록 밖</span>
                {:else}
                  <span class="tv-tag" class:pt={r.on.includes('HELD')} class:strong={r.on.includes('CANDIDATE')}>{r.on.map((o) => ON_LABEL[o] ?? o).join(' · ')}</span>
                  {#if b}
                    <span class="tv-sub">
                      {b.playbook ? say('playbook', b.playbook, b.playbook) : ''}
                      · {say('entryState', b.entry_state, b.entry_state)}
                      {#if b.arm_distance_atr_ppm !== null} · E {priceText(b.entry)}까지 {(b.arm_distance_atr_ppm / 1_000_000).toFixed(2)} ATR{/if}
                    </span>
                  {/if}
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    {#if items.length > PC_ROWS}<p class="tv-mut more">{items.length}종목 중 {PC_ROWS} — 전부는 종목 › 관심종목</p>{/if}
  {/if}
{/snippet}

{#if visible}
  <!-- 폰에서 목록이 없으면(받지 못함 · 읽지 못함) 요약 · [전체 보기] 없이 짧은 한 줄만 — 받지 못함은 머리 상태 줄이 이미 말한다. -->
  <Zone id="M" title={V2_ZONES.M.title} {meta} action={{ href: '/stock/watch', label: '종목 › 관심종목 →' }} body={phoneGap ? undefined : listBody}>
    {#if d !== null && d.interest.ledger.status === 'UNREADABLE'}
      <p class="tv-mut" use:tip={d.interest.ledger.blank_reason ?? null}>관심 기록을 읽지 못함</p>
    {:else if d !== null && d.interest.items === null}
      <p class="tv-mut" use:tip={d.interest.items_blank_reason ?? null}>관심 목록을 읽지 못함</p>
    {/if}
  </Zone>
{/if}

<style>
  .nx {
    font-size: var(--fs-14);
    margin-left: 6px;
  }

  .more {
    margin: 6px 0 0;
  }
</style>
