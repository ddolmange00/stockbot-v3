<script lang="ts">
  /**
   * P 자동매매 간단히(v2 장중, V2BriefLive) — 러너 원천 `ui.runtime_auto.v1`(시장마다) 그대로: 러너 상태 · 마지막 기록 시각 ·
   * 후보 깔때기(열린 후보 → 셋업 준비 → 진입 조건 대기 → 진입 신호 → 주문 대기, 오늘 주문 · 체결) · 오늘 체결 매수/매도 ·
   * 미진입 사유(많은 순 셋) · 보유 수. 자세한 화면은 자동매매(MarketDesk).
   */
  import { desk } from '../../../data/client.svelte';
  import type { RuntimeAutoData } from '../../../data/runtime';
  import { ago, kstStamp } from '../../../format';
  import { say } from '../../../glossary';
  import { now } from '../../../now.svelte';
  import type { BriefMarket } from '../../../router.svelte';
  import { tip } from '../../../shell/tooltip.svelte';
  import Term from '../../../widgets/Term.svelte';
  import FactList, { type Fact } from '../../../widgets/FactList.svelte';
  import PhoneRow from '../../../widgets/PhoneRow.svelte';
  import PhoneStats from '../../../widgets/PhoneStats.svelte';
  import { viewport } from '../../../shell/viewport.svelte';
  import SkLines from '../../../widgets/skeleton/SkLines.svelte';
  import { systemWords } from '../../system/words';
  import { fillsTodayText } from '../../auto/view';
  import { V2_ZONES } from '../board';
  import TopicBody from '../TopicBody.svelte';
  import Zone from '../Zone.svelte';

  let { market }: { market: BriefMarket } = $props();

  const topic = $derived(market === 'KR' ? desk.runtimeAutoKr : desk.runtimeAutoUs);
  const topicId = $derived(market === 'KR' ? 'runtimeAutoKr' : 'runtimeAutoUs');
  const SHOWN = ['CANDIDATES', 'SCENARIO_READY', 'ARMED', 'TRIGGERED', 'ORDERS_WAITING'] as const;
  const meta = $derived.by(() => {
    const d = topic.env?.data;
    if (!d) return '';
    const s = d.runtime_source;
    const at = s.as_of ? `${kstStamp(s.as_of, now.ms)} (${ago(s.as_of, now.ms)})` : (s.as_of_blank_reason ?? '기록 시각 없음');
    return { tone: s.status === 'READY' ? ('ok' as const) : ('warn' as const), text: `${say('runtimeSource', s.status, s.status)} · ${at}`, tip: s.blank_reason ?? `러너 원천 ${s.status}` };
  });
  const stage = (d: RuntimeAutoData, id: string) => d.funnel?.stages.find((s) => s.stage === id) ?? null;
  /** 제어 줄 — 킬 사유 문장 안 개발 이름(operator:dashboard 등)은 말로. */
  function controlText(d: RuntimeAutoData): string {
    const k = d.control?.kill;
    return k?.engaged ? `킬 켜짐${k.reason ? ` — ${systemWords(k.reason).text}` : ''}` : '일시정지';
  }

  /** 폰 시트의 이름–값 줄 — 단계 다섯(빈 단계는 서버 사유) · 오늘 체결 · 보유 · 제어(켜졌을 때만). 값은 서버 그대로. */
  function phoneFacts(d: RuntimeAutoData): Fact[] {
    const out: Fact[] = d.funnel
      ? SHOWN.map((id) => {
          const s = stage(d, id);
          return { label: say('runnerFunnel', id), value: s?.count != null ? String(s.count) : null, why: s?.blank_reason ?? '서버가 이 단계 수를 싣지 않음' };
        })
      : [{ label: '후보 단계', value: null, why: d.candidates_blank_reason ?? '후보 단계 정보 없음' }];
    out.push(
      { label: say('runnerFunnel', 'FILLS_TODAY'), value: d.today?.fills ? fillsTodayText(d.today.fills) : null, why: d.today?.fills_blank_reason ?? '오늘 체결 정보 없음' },
      { label: '보유', value: d.positions === null ? null : `${d.positions.length}종목`, why: d.positions_blank_reason ?? '목록을 읽지 못함' },
    );
    if (d.control?.kill.engaged || d.control?.paused) {
      out.push({ label: '제어', value: controlText(d) });
    }
    return out;
  }
</script>

<Zone id="P" title={V2_ZONES.P.title} {meta} action={{ href: '/auto/candidates', label: '자동매매 →' }}>
  {#snippet body(brief)}
  <TopicBody state={topic} topic={topicId}>
    {#snippet skeleton()}<SkLines lines={5} />{/snippet}
    {#snippet children(env)}
      {@const d = env.data}
      {#if brief}
        <!-- 폰 요약(2026-10-26 폰 문법) = 큰 숫자 둘(열린 후보 · 오늘 체결) + 한 줄씩. 단계별 수 · 기준은 [전체 보기] 시트. -->
        {@const cand = stage(d, 'CANDIDATES')}
        {@const trig = stage(d, 'TRIGGERED')}
        {@const wait = stage(d, 'ORDERS_WAITING')}
        {#if d.control?.kill.engaged || d.control?.paused}
          <PhoneRow title="제어" line={controlText(d)} lineTone="accent" />
        {/if}
        <!-- 폰(10-27 폰 시안 문법): 단계 수 · 오늘 체결 · 보유를 숫자 칸 두 줄로(서버 깔때기 · 체결 · 보유 수 그대로). -->
        <PhoneStats
          label="자동매매 지금"
          stats={[
            { label: say('runnerFunnel', 'CANDIDATES'), value: cand?.count != null ? cand.count.toLocaleString('ko-KR') : null, why: d.funnel ? '값 없음' : '후보 단계 정보 없음' },
            { label: '진입 신호', value: trig?.count != null ? String(trig.count) : null, tone: null, why: '값 없음' },
            { label: '주문 대기', value: wait?.count != null ? String(wait.count) : null, why: '값 없음' },
            { label: '오늘 매수 체결', value: d.today?.fills ? String(d.today.fills.buy) : null, why: '체결 기록 없음' },
            { label: '오늘 매도 체결', value: d.today?.fills ? String(d.today.fills.sell) : null, why: '체결 기록 없음' },
            { label: '보유', value: d.positions === null ? null : String(d.positions.length), unit: '종목', why: '보유 목록을 읽지 못함' },
          ]}
        />
      {:else if viewport.narrow}
        <!-- 시트 = 단계마다 한 줄(이름 | 수, 빈 단계는 서버 사유) + 오늘 체결 · 보유 · 제어. 기준 문장은 맨 아래 회색. -->
        <FactList label="자동매매 단계" facts={phoneFacts(d)} />
        {#if d.funnel?.rule}<p class="rule">{d.funnel.rule}</p>{/if}
      {:else if d.funnel}
        <div class="funnel" use:tip={d.funnel.rule}>
          {#each SHOWN as id, i (id)}
            {@const s = stage(d, id)}
            <div class="st">
              <span class="v tnum" class:pt={id === 'TRIGGERED' && (s?.count ?? 0) > 0} class:muted={s?.count === null || s === null} use:tip={s?.blank_reason ?? null}>{s?.count ?? '—'}</span>
              <span class="k"><Term domain="runnerFunnel" code={id} /></span>
            </div>
            {#if i < SHOWN.length - 1}<span class="arr" aria-hidden="true">›</span>{/if}
          {/each}
        </div>
      {:else}
        <p class="tv-mut" use:tip={d.candidates_blank_reason ?? null}>후보 단계 정보 없음</p>
      {/if}
      {#if !brief && !viewport.narrow}
      <dl class="tv-kv kv">
        <dt>오늘 체결</dt>
        <dd use:tip={d.today?.fills_blank_reason ?? null}>{d.today?.fills ? fillsTodayText(d.today.fills) : '—'}</dd>
        <dt>보유</dt>
        <dd use:tip={d.positions === null ? d.positions_blank_reason : null}>{d.positions === null ? '목록을 읽지 못함' : `${d.positions.length}종목`}</dd>
        {#if d.control?.kill.engaged || d.control?.paused}
          <dt>제어</dt>
          <dd class="warn">{controlText(d)}</dd>
        {/if}
      </dl>
      {/if}
    {/snippet}
  </TopicBody>
  {/snippet}
</Zone>

<style>
  .funnel {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: 6px 4px;
    margin-bottom: 14px;
  }

  .st {
    display: grid;
    min-width: 52px;
  }

  .v {
    font-family: var(--f-mono);
    font-size: var(--fs-20);
  }

  .v.pt {
    color: var(--pt);
  }

  .v.muted {
    color: var(--ink3);
  }

  .k {
    font-size: var(--fs-12);
    color: var(--ink3);
    white-space: nowrap;
  }

  .arr {
    color: var(--line2);
    padding: 0 4px 18px;
  }

  .warn {
    color: var(--warn);
  }

  .rule {
    margin: 12px 0 0;
    font-size: var(--fs-aux);
    line-height: 1.45;
    color: var(--ink3);
  }
</style>
