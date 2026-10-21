<script lang="ts">
  /**
   * O 집중 종목 · 진입선 근처(v2 장중, V2BriefLive) — 러너 `ui.lists.v1` 의 오늘 후보 목록(봇이 오늘 장중 관찰하는 종목) 그대로:
   * 셋업(플레이북) · 진입 상태 · 현재가 · 진입선 E · E까지 ATR(서버 `arm_distance_atr_ppm`) · 손절 H · 무효 X · 등급.
   * 정렬 = E까지 ATR 가까운 순(값 순서만 — 서버 값). 거리 · 등급 · 상태는 화면이 만들지 않는다.
   */
  import type { ListsEnvelope, ListRow } from '../../../data/lists';
  import { say } from '../../../glossary';
  import { analysisPath } from '../../../nav';
  import type { BriefMarket } from '../../../router.svelte';
  import { router } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import { priceText } from '../../analysis/view';
  import { V2_ZONES } from '../board';
  import Zone from '../Zone.svelte';

  let { market, env, error }: { market: BriefMarket; env: ListsEnvelope | null; error: string | null } = $props();

  const block = $derived(env?.data.candidate ?? null);
  const rows = $derived.by((): ListRow[] => {
    const items = block?.items ?? [];
    return [...items].sort((a, b) => (a.arm_distance_atr_ppm ?? Infinity) - (b.arm_distance_atr_ppm ?? Infinity)).slice(0, 12);
  });
  const meta = $derived(
    env === null
      ? error
        ? { tone: 'warn' as const, text: '목록을 받지 못함', tip: error }
        : V2_ZONES.O.model
      : { tone: 'muted' as const, text: `오늘 후보 ${block?.count ?? '—'} · E까지 ATR 가까운 순`, tip: '러너 후보 목록(1분마다 게시) — 거리 · 등급 · 상태는 서버 값' },
  );
  const atr = (ppm: number | null) => (ppm === null ? null : ppm / 1_000_000);
  /** 눈금 0 · 0.5 · 1.0 · 1.5 ATR 위 점 위치(배치 기하만). */
  const dotX = (d: number) => `${(Math.max(0, Math.min(1.5, d)) / 1.5) * 100}%`;
  const stateTone = (s: string) => (s === 'TRIGGERED' || s === 'ORDER_PENDING' ? 'pt' : s === 'WATCH' || s === 'ARMED' ? 'strong' : '');
</script>

<Zone id="O" title={V2_ZONES.O.title} {meta} action={{ href: '/auto/setups', label: '자동매매 › 셋업 →' }}>
  {#if env === null}
    {#if error}<p class="tv-gap"><span class="tv-tag">받지 못함</span><span>후보 목록 — {error}</span></p>{:else}<SkLines lines={6} />{/if}
  {:else if block === null || block.items === null}
    <p class="tv-gap"><span class="tv-tag">원천 없음</span><span>러너 후보 목록을 읽지 못함 — {block?.blank_reason ?? '서버가 사유를 싣지 않음'}</span></p>
  {:else if rows.length === 0}
    <p class="tv-mut">오늘 후보 없음 — 러너가 오늘 장중 관찰하는 종목이 없다</p>
  {:else}
    <div class="tv-ox">
      <table class="tv-tb m-stack" style="min-width: 760px">
        <thead>
          <tr><th>종목</th><th>셋업</th><th>상태</th><th class="r">현재가</th><th class="r">진입선 E</th><th>E까지</th><th class="r">손절 H · 무효 X</th><th class="r">등급</th></tr>
        </thead>
        <tbody>
          {#each rows as r (r.candidate_id)}
            {@const d = atr(r.arm_distance_atr_ppm)}
            <tr>
              <td>{#if r.symbol}<button type="button" class="link" onclick={() => router.navigate(analysisPath(market, r.symbol!))}>{r.name ?? r.symbol}</button>{:else}<span class="name" use:tip={r.why.symbol ?? null}>{r.name ?? r.instrument_id}</span>{/if}</td>
              <td class="tv-sub" use:tip={r.why.playbook ?? null}>{r.playbook ? say('playbook', r.playbook, r.playbook) : '—'}</td>
              <td><span class="tv-tag {stateTone(r.entry_state)}">{say('entryState', r.entry_state, r.entry_state)}</span></td>
              <td class="r" data-l="현재가" use:tip={r.quote ? r.quote.source : (r.why.quote ?? null)}>{r.quote ? priceText(r.quote.price) : '—'}</td>
              <td class="r" data-l="진입선 E" use:tip={r.why.entry ?? null}>{priceText(r.entry)}</td>
              <td data-l="E까지" use:tip={d === null ? (r.why.arm_distance_atr ?? r.why.arm_distance_atr_ppm ?? 'E까지 거리 없음') : null}>
                {#if d === null}
                  <span class="tv-mut">거리 없음</span>
                {:else}
                  <span class="dist">
                    <span class="track" aria-hidden="true"><i class="tick" style:left="33.3%"></i><i class="tick" style:left="66.6%"></i><i class="dot" class:near={d <= 0.4} class:over={d <= 0} style:left={dotX(d)}></i></span>
                    <span class="tnum" class:near={d <= 0.4}>{d <= 0 ? 'E 넘음' : `${d.toFixed(2)} ATR`}</span>
                  </span>
                {/if}
              </td>
              <td class="r tv-sub" data-l="손절 H · 무효 X">{priceText(r.stop)} · {priceText(r.structure_floor)}</td>
              <td class="r m-end" data-l="등급" use:tip={r.grade === null ? (r.why.grade ?? null) : null}>{r.grade ?? '—'}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    <p class="tv-mut foot">눈금 0 · 0.5 · 1.0 · 1.5 ATR · 목록 {block.count ?? rows.length}종목 중 {rows.length}</p>
  {/if}
</Zone>

<style>
  .dist {
    display: inline-flex;
    align-items: center;
    gap: 10px;
  }

  .track {
    position: relative;
    width: 96px;
    height: 10px;
    flex: none;
  }

  .track::before {
    content: '';
    position: absolute;
    left: 0;
    right: 0;
    top: 4px;
    height: 2px;
    background: var(--s3);
  }

  .tick {
    position: absolute;
    top: 1px;
    width: 1px;
    height: 8px;
    background: var(--line2);
  }

  .dot {
    position: absolute;
    top: 0;
    width: 10px;
    height: 10px;
    margin-left: -5px;
    border-radius: 50%;
    background: var(--ink3);
  }

  .dot.near {
    background: var(--ink);
  }

  .dot.over {
    background: var(--pt);
  }

  .near {
    color: var(--ink);
  }

  .foot {
    margin: 6px 0 0;
  }
</style>
