<script lang="ts">
  /**
   * M 관심종목 현황(v2 장전 · 장마감, V2BriefPre) — 정민님 관심 목록(`ui.lists.v1` interest — C10 원장 순서) 축약판:
   * 현재가 · 등락률(서버 — 직전 완료 종가 대비) · 가장 새 공시 · 뉴스 한 줄 · 다음 일정 · 셋업 현황(봇 좌표 `on[]` + 같은 종목의
   * 후보 · 워치 행이 있으면 그 셋업 · 진입 상태 · E까지 ATR). 값은 서버 것 그대로, 화면은 종목으로 행을 잇기만 한다.
   * 편집 · 빼기는 종목 › 관심종목.
   */
  import type { ListRow, ListsEnvelope } from '../../../data/lists';
  import { kstStamp, pct } from '../../../format';
  import { say } from '../../../glossary';
  import { analysisPath } from '../../../nav';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { router } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import { priceText } from '../../analysis/view';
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
        : V2_ZONES.M.model
      : { tone: 'muted' as const, text: `${items.length}종목${d.as_of ? ` · ${kstStamp(d.as_of, now.minute)}` : ''}`, tip: '관심 원장 순서 · 시세는 서버(KIS 종목 시세 스윕 · 러너 기준가)' },
  );
  const KIND: Readonly<Record<string, string>> = { DISCLOSURE: '공시', NEWS: '뉴스', FILING: '공시' };
  import ContractGap from '../../../widgets/state/ContractGap.svelte';
</script>

<Zone id="M" title={V2_ZONES.M.title} {meta} action={{ href: '/stock/watch', label: '종목 › 관심종목 →' }}>
  {#if d === null}
    {#if error}<p class="tv-gap"><span class="tv-tag">받지 못함</span><span>관심 목록 — {error}</span></p>{:else}<SkLines lines={5} />{/if}
  {:else if d.interest.ledger.status === 'UNREADABLE'}
    <p class="tv-gap"><span class="tv-tag">읽지 못함</span><span>관심 기록 — {d.interest.ledger.blank_reason ?? '서버가 사유를 싣지 않음'}</span></p>
  {:else if d.interest.items === null}
    <p class="tv-gap"><span class="tv-tag">원천 없음</span><span>{d.interest.items_blank_reason ?? '관심 행을 꾸리지 못함 — 서버가 사유를 싣지 않음'}</span></p>
  {:else if items.length === 0}
    <p class="tv-mut">{d.interest.ledger.blank_reason ?? '관심에 넣은 종목 없음 — 종목분석 머리의 ♥ 로 넣는다'}</p>
  {:else}
    <div class="tv-ox">
      <table class="tv-tb m-stack" style="min-width: 860px">
        <thead><tr><th>종목</th><th class="r">현재가</th><th class="r">등락률</th><th>최신 공시 · 뉴스</th><th>다음 일정</th><th>셋업 현황</th></tr></thead>
        <tbody>
          {#each items as r (r.symbol)}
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
    <ContractGap field="관심 행의 공시 · 뉴스 호재 · 악재 판정" reason="관심 행은 최신 제목만 — 판정은 이벤트 탭(ui.event_radar.v1)" />
  {/if}
</Zone>

<style>
  .nx {
    font-size: var(--fs-13);
    margin-left: 6px;
  }
</style>
