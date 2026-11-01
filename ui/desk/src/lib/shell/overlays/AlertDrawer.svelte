<script lang="ts">
  /**
   * 알림 센터 드로어 — DESK-1018 §3.4(상단 바 종 → 오른쪽 드로어, 폰 = 아래 시트). 서버 `ui.alert_feed.v1` 두 시장을 그린다:
   *  - 맨 위 한 줄 = 시스템 경보 요약(주의 목록 · 마스터 경보와 섞지 않고 링크만) · 그 아래 운영(조치 요청 — `ui.safety.v1 owner_requests` 그대로, 조치 먼저)
   *  - 원천을 못 읽은 줄(원인 코드 · 사유) — 빈 목록을 "조용함"으로 그리지 않는다
   *  - 단계 ①–④(서버 순서), 접힌 줄(×N)은 펼치면 각 줄, 줄을 누르면 그 서랍(포지션 · 후보 · 종목). ①은 폰에서 맨 위에 붙는다
   *  - ④ 머리의 [관심 목록] = C10 관심 목록 드로어(`InterestDrawer.svelte` — 넣기 · 빼기 · 순서 · 메모)
   *  - ③④ 줄마다 [끄기](C11 — 데스크의 끄기 기록, `alertMutes.ts`), 꺼 둔 묶음은 단계마다 '끈 알림 N' 아래로 접힘(빠지지 않음) · 꺼 둔 알림 목록과 [다시 켜기]
   *  - 브라우저 알림 끄기
   * 판정 · 순서 · 접기는 서버. 여기서 하는 것은 두 시장을 같은 규칙(단계 → 최신)으로 잇는 것과 시각 표기뿐.
   */
  import { onMount } from 'svelte';
  import { headClause, reasonText } from '../../blank';
  import { viewport } from '../viewport.svelte';
  import { desk, retryTopic } from '../../data/client.svelte';
  import { ALERT_TIERS, sourceLines, tierTotals, type AlertGroup, type AlertRow, type AlertTier } from '../../data/alertFeed';
  import { fetchAlertMutes, mutable, postAlertMute, type AlertMutesData } from '../../data/alertMutes';
  import { describeError, currentError } from '../../data/protocol';
  import { kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { now } from '../../now.svelte';
  import Term from '../../widgets/Term.svelte';
  import Blank from '../../widgets/state/Blank.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import { NOTIFY_LABEL, alertCentre } from '../alerts.svelte';
  import { caution } from '../caution.svelte';
  import Drawer from '../Drawer.svelte';
  import { overlays, type OverlayEntry } from '../overlay.svelte';
  import { tip } from '../tooltip.svelte';

  let { entry }: { entry: OverlayEntry } = $props();

  const TIER_MARK: Record<AlertTier, string> = { HOLDING_PROTECTION: '①', HOLDING_EVENT: '②', CANDIDATE: '③', INTEREST: '④' };
  const TIER_NUM: Record<AlertTier, string> = { HOLDING_PROTECTION: '1', HOLDING_EVENT: '2', CANDIDATE: '3', INTEREST: '4' };
  /** 공시 호재 · 악재 · 중립(서버 `tone`). */
  const TONE_WORD = { GOOD: '호재', BAD: '악재', NEUTRAL: '중립' } as const;

  const feeds = $derived(alertCentre.feeds);
  const groups = $derived(alertCentre.groups);
  const totals = $derived(tierTotals(feeds));
  const sources = $derived(sourceLines(feeds));
  const windowDays = $derived(feeds.find((f) => f !== null)?.window_days ?? null);
  const errors = $derived(
    (['alertFeedKr', 'alertFeedUs'] as const)
      .map((id) => ({ id, market: id === 'alertFeedKr' ? '국장' : '미장', error: currentError(desk[id]) }))
      .filter((e) => e.error !== null),
  );
  const loading = $derived(feeds.every((f) => f === null) && errors.length === 0);
  const requests = $derived(desk.safety.env?.data.owner_requests ?? null);
  const safetyBlank = $derived(desk.safety.env?.data.blank_reason ?? null);

  // C11 — 꺼 둔 알림(데스크의 끄기 기록). 끄기 판정(③④만 · 이미 꺼짐 · 사전에 없는 종목)은 서버가 한다.
  let mutes = $state<AlertMutesData | null>(null);
  let muteNote = $state<string | null>(null);
  let muteBusy = $state<string | null>(null);
  async function loadMutes() {
    const got = await fetchAlertMutes();
    if (got.ok) {
      mutes = got.value.data;
      muteNote = null;
    } else muteNote = `꺼 둔 알림 목록을 읽지 못함 — ${got.error.message}`;
  }
  async function setMute(ask: { market: 'KR' | 'US'; symbol: string; tier: number }, action: 'MUTE' | 'UNMUTE') {
    if (!mutes) {
      await loadMutes();
      if (!mutes) return;
    }
    const key = `${ask.market}:${ask.symbol}:${ask.tier}:${action}`;
    muteBusy = key;
    const got = await postAlertMute(mutes.csrf_token, { ...ask, action });
    muteBusy = null;
    if (got.ok) {
      mutes = got.value.data;
      muteNote = null;
      // 피드가 꺼짐 표시를 서버에서 다시 받는다.
      retryTopic('alertFeedKr');
      retryTopic('alertFeedUs');
    } else muteNote = got.error.message;
  }
  let openMuted = $state<ReadonlySet<string>>(new Set());
  function toggleMuted(tier: string) {
    const next = new Set(openMuted);
    if (next.has(tier)) next.delete(tier);
    else next.add(tier);
    openMuted = next;
  }

  let open = $state<ReadonlySet<string>>(new Set());
  function toggle(key: string) {
    const next = new Set(open);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    open = next;
  }

  /** 줄의 서랍 — 서버 `link` 그대로. */
  function go(row: AlertRow, event: MouseEvent) {
    const id = row.link.id;
    if (id === null) return;
    const returnFocus = event.currentTarget as HTMLElement;
    if (row.link.drawer === 'runtimePosition') overlays.open('drawer', { type: 'runtimePosition', id }, { returnFocus });
    else if (row.link.drawer === 'runtimeCandidate') overlays.open('drawer', { type: 'runtimeCandidate', id }, { returnFocus });
    else overlays.open('drawer', { type: 'symbol', market: row.market, code: id }, { returnFocus });
  }

  function who(row: AlertRow): string {
    // 실거래 켜짐 · 꺼짐은 종목이 아니라 계좌의 일.
    if (row.kind === 'LIVE_APPROVAL_CHANGED' && row.account_id) return `계좌 ${row.account_id}`;
    const parts = [row.name, row.symbol].filter((v): v is string => v !== null);
    return parts.length ? parts.join(' ') : `종목 기호 없음 — ${reasonText(row.why.symbol ?? null)}`;
  }

  /** 원인 코드의 사전 — 후보 탈락 = 후보 종료 사유, 시나리오 개정 = 플레이북, 그 밖 = 관리 원인(사유 레지스트리). */
  function causeDomain(row: AlertRow): 'terminal' | 'playbook' | 'alertCause' {
    if (row.kind === 'CANDIDATE_DROPPED') return 'terminal';
    if (row.kind === 'SCENARIO_REVISED') return 'playbook';
    return 'alertCause';
  }

  /** 줄의 근거(툴팁만) — 시각 근거 · 계좌 · 원천 · 러너 원문. 화면 줄에는 원 id · 코드를 싣지 않는다. */
  /** 손절선 근처 판정의 한계(리드 10-18 — 정직하게 한 줄): 서버가 알림을 읽을 때만 잰다. */
  const NEAR_STOP_LIMIT =
    '근처 판정은 알림을 읽을 때(데스크가 열린 동안 15초마다)만 함 — 그 사이 잠깐 들어갔다 나온 것은 놓칠 수 있고, 데스크 서버를 다시 켜면 그 전 근처 기록은 없음';

  function evidence(row: AlertRow): string {
    return [
      say('alertAtBasis', row.at_basis),
      row.account_id ? `계좌 ${row.account_id}` : null,
      `원천 ${row.source.kind} ${row.source.id}`,
      row.detail ? `러너 기록 ${row.detail}` : null,
      row.kind === 'NEAR_STOP' || row.kind === 'NEAR_STOP_CLEARED' ? NEAR_STOP_LIMIT : null,
    ]
      .filter((v): v is string => v !== null)
      .join(' · ');
  }

  function inTier(tier: AlertTier): AlertGroup[] {
    return groups.filter((g) => g.tier_code === tier);
  }

  function when(iso: string | null, why: string | undefined): string {
    return iso ? kstStamp(iso, now.ms) : `시각 없음 — ${reasonText(why ?? null)}`;
  }

  onMount(() => {
    alertCentre.markSeen();
    void loadMutes();
  });
</script>

<Drawer {entry} title="알림 센터">
  {#snippet subtitle()}
    {#if loading}
      알림 불러오는 중
    {:else}
      {#each ALERT_TIERS as t, i (t)}{i ? ' · ' : ''}{say('alertTier', t)} {totals[t]}{/each}
      {#if windowDays !== null}· 최근 {windowDays}일{/if}
    {/if}
  {/snippet}

  <div class="feed">
  <!-- 시스템 경보는 주의 목록 소유 — 여기는 한 줄 요약과 링크만(두 목록을 섞지 않음). -->
  <p class="system">
    <span>시스템 경보 {caution.view.items.length}건{caution.unacked.length ? ` · 미확인 ${caution.unacked.length}건` : ''}</span>
    <button type="button" class="link" onclick={() => overlays.open('drawer', { type: 'caution', focus: 'all' })}>주의 목록</button>
  </p>

  <section class="ops">
    <h3>
      운영
      {#if requests}<span class="n">조치 요청 열림 {requests.open ?? '?'} · 주의 {requests.attention ?? '?'}</span>{/if}
    </h3>
    {#if requests === null && desk.safety.env === null && desk.safety.kind !== 'error'}
      <p class="none">조치 요청 불러오는 중</p>
    {:else if requests === null}
      <Blank reason={safetyBlank ?? (desk.safety.kind === 'error' ? describeError(desk.safety.error) : null)} compact />
    {:else if requests.items.length}
      <ul>
        {#each requests.items as r, i (`${r.id ?? '#'}:${i}`)}
          <li class="row">
            <button
              type="button"
              class="hit"
              onclick={() => overlays.open('drawer', { type: 'caution', focus: 'requests' })}
              use:tip={r.id ? `원 코드 ${r.id}` : null}
            >
              <span class="t">
                {#if r.severity}<span class="sev"><Term domain="severity" code={r.severity} /></span>{/if}
                <span>{r.title ?? `제목 없음 — ${reasonText(requests.blank_reason)}`}</span>
                {#if r.since}<span class="at tnum">{kstStamp(r.since, now.ms)} 부터</span>{/if}
              </span>
            </button>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="none">열린 조치 요청 0건{requests.blank_reason ? ` — ${requests.blank_reason}` : ''}</p>
    {/if}
  </section>

  {#each errors as e (e.id)}
    <p class="cause warn-t">
      {e.market} 알림 조회 실패 — {e.error ? describeError(e.error) : ''}
      <button type="button" class="link" onclick={() => retryTopic(e.id)}>다시 시도</button>
    </p>
  {/each}

  {#if sources.length}
    <ul class="causes" aria-label="읽지 못한 원천">
      {#each sources as s, i (`${s.market}:${s.name}:${i}`)}
        <li class="cause">
          <span class="mk">{s.market === 'KR' ? '국장' : '미장'}</span>
          <Term domain="alertSource" code={s.name} /> · <Term domain="alertSourceStatus" code={s.status} />
          {#if s.blank_reason}{#if viewport.narrow}<span class="d" use:tip={s.blank_reason}> — {headClause(s.blank_reason).head}</span>{:else}<span class="d"> — {s.blank_reason}</span>{/if}{/if}
        </li>
      {/each}
    </ul>
  {/if}

  {#if loading}
    {#each ALERT_TIERS as t (t)}
      <section aria-busy="true">
        <h3>{TIER_MARK[t]} {say('alertTier', t)}</h3>
        <ul><li class="row"><Skeleton width="48%" height="14px" /><Skeleton width="72%" height="12px" /></li></ul>
      </section>
    {/each}
  {:else}
    {#each ALERT_TIERS as t (t)}
      {@const all = inTier(t)}
      {@const list = all.filter((g) => !g.muted)}
      {@const muted = all.filter((g) => g.muted)}
      <section class="tier" class:pin={t === 'HOLDING_PROTECTION'}>
        <h3>
          <span class="tb tb-{t}" aria-hidden="true">{TIER_NUM[t]}</span>{say('alertTier', t)}
          <span class="n">{list.length}</span>
          {#if t === 'INTEREST'}
            <!-- C10: ④ 의 종목 = 열린 후보 · 요청한 종목 · 관심 목록(서버 sources 의 interest_list 줄) — 넣기 · 빼기 · 순서는 관심 목록 드로어. -->
            <button
              type="button"
              class="link"
              onclick={(e) => overlays.open('drawer', { type: 'interest', market: null, symbol: null }, { returnFocus: e.currentTarget as HTMLElement })}
            >관심 목록</button>
          {/if}
        </h3>
        {#if list.length}
          <ul>
            {#each list as g (g.key)}{@render groupRow(g)}{/each}
          </ul>
        {:else}
          <!-- 조회 실패 시장이 있으면 '0건'이 아님(G2-T3 L1) — 받은 시장만의 수다. -->
          <p class="none okline">{#if errors.length}<span class="warn-t">{errors.map((e) => e.market).join(' · ')} 조회 실패 — 받은 시장만 0</span>{:else}<span class="okdot" aria-hidden="true"></span>최근 {windowDays ?? '?'}일 0{sources.length ? ' · 읽지 못한 원천 제외' : ''}{/if}</p>
        {/if}
        {#if muted.length}
          <button type="button" class="more" aria-expanded={openMuted.has(t)} onclick={() => toggleMuted(t)}>
            끈 알림 {muted.length}건 — {openMuted.has(t) ? '접기' : '펼치기'}
          </button>
          {#if openMuted.has(t)}
            <ul class="members">
              {#each muted as g (g.key)}{@render groupRow(g)}{/each}
            </ul>
          {/if}
        {/if}
      </section>
    {/each}

    <section>
      <h3>끈 목록 <span class="n">{mutes ? mutes.mutes.length : '?'}</span></h3>
      {#if muteNote}<p class="cause warn-t">{muteNote}</p>{/if}
      {#if mutes === null}
        <p class="none">{muteNote ? '목록 없이 — 피드의 꺼짐 표시만' : '불러오는 중'}</p>
      {:else if mutes.ledger.status === 'UNREADABLE'}
        <p class="cause warn-t">끄기 기록을 읽지 못함 — 꺼 둔 알림도 모두 보임 · {mutes.ledger.blank_reason ?? ''}</p>
      {:else if mutes.mutes.length === 0}
        <p class="none">꺼 둔 알림 없음</p>
      {:else}
        <ul>
          {#each mutes.mutes as m (`${m.market}:${m.symbol}:${m.tier}`)}
            <li class="row" use:tip={`끈 사람 ${m.actor}`}>
              <span class="t">
                <span class="who">{[m.name, m.symbol].filter((v) => v !== null).join(' ')}</span>
                <span class="mk">{m.market === 'KR' ? '국장' : '미장'} · {say('alertTier', m.tier === 3 ? 'CANDIDATE' : 'INTEREST')}</span>
                {#if m.at}<span class="at tnum">{kstStamp(m.at, now.ms)}</span>{/if}
                <button
                  type="button"
                  class="link"
                  disabled={muteBusy !== null}
                  onclick={() => void setMute({ market: m.market, symbol: m.symbol, tier: m.tier }, 'UNMUTE')}
                >다시 켜기</button>
              </span>
              {#if m.note}<span class="d">{m.note}</span>{/if}
            </li>
          {/each}
        </ul>
      {/if}
    </section>

    <!-- 생산자 없는 알림 종류 — 화면에 그리지 않고 시스템 › 계약 공백 목록에만(FIX-1021 B6). -->
  {/if}
  </div>

  {#snippet footer()}
    <button
      type="button"
      class="link"
      disabled={alertCentre.notify === 'unsupported' || alertCentre.notify === 'denied'}
      onclick={() => void alertCentre.toggleNotify()}
    >
      브라우저 알림 — {NOTIFY_LABEL[alertCentre.notify]}
    </button>
  {/snippet}
</Drawer>

<!-- 한 묶음 — 대표 줄(최신) · 펼치면 각 줄 · ③④ 는 [끄기] / 꺼 둔 것은 [다시 켜기]. -->
{#snippet groupRow(g: AlertGroup)}
  {@const head = g.members[0]}
  <li class="row">
    <button type="button" class="hit" disabled={head.link.id === null} onclick={(ev) => go(head, ev)} use:tip={evidence(head)}>
      <span class="t">
        <span class="kind"><Term domain="alertKind" code={g.kind} /></span>
        {#if head.tone}<span class="tone {head.tone}">{TONE_WORD[head.tone]}</span>{/if}
        <span class="who">{who(head)}</span>
        <span class="mk">{g.market === 'KR' ? '국장' : '미장'}</span>
        {#if g.count > 1}<span class="fold tnum">×{g.count}</span>{/if}
        <span class="at tnum">{when(g.last_at, head.why.at)}</span>
      </span>
      <span class="d">
        {head.text}
        {#if head.strategy}· <Term domain="strategy" code={head.strategy} />{/if}
        {#if head.cause}· <Term domain={causeDomain(head)} code={head.cause} />{/if}
      </span>
    </button>
    <span class="acts">
      {#if g.count > 1}
        <button type="button" class="more" aria-expanded={open.has(g.key)} onclick={() => toggle(g.key)}>
          {open.has(g.key) ? '접기' : `펼치기 — ${when(g.first_at, undefined)} 부터 ${g.count}건`}
        </button>
      {/if}
      {#if g.symbol !== null && mutable(g.tier, mutes?.limits ?? null)}
        {@const ask = { market: g.market, symbol: g.symbol ?? '', tier: g.tier }}
        <button
          type="button"
          class="more"
          disabled={muteBusy !== null}
          aria-label={g.muted ? `${who(head)} ${say('alertTier', g.tier_code)} 알림 다시 켜기` : `${who(head)} ${say('alertTier', g.tier_code)} 알림 끄기`}
          onclick={() => void setMute(ask, g.muted ? 'UNMUTE' : 'MUTE')}
        >{g.muted ? '다시 켜기' : '끄기'}</button>
      {/if}
    </span>
    {#if g.count > 1 && open.has(g.key)}
      <ul class="members">
        {#each g.members as m (m.key)}
          <li>
            <button type="button" class="hit sub" disabled={m.link.id === null} onclick={(ev) => go(m, ev)} use:tip={evidence(m)}>
              <span class="at tnum">{when(m.at, m.why.at)}</span>
              {#if m.tone}<span class="tone {m.tone}">{TONE_WORD[m.tone]}</span>{/if}
              <span class="d">{m.text}</span>
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  </li>
{/snippet}

<style>
  /* 단계 표지(시안 OvAlert) — ① 보유 보호 = 상승색, ② 보유 사건 = 주의, ③ 후보 = 진회색, ④ 관심 = 옅은 회색. */
  .tb {
    display: inline-grid;
    place-items: center;
    width: 18px;
    height: 18px;
    margin-right: 6px;
    border-radius: 50%;
    font-size: var(--fs-12);
    font-weight: 600;
    color: #fff;
    background: var(--ink3);
  }
  .tb-HOLDING_PROTECTION {
    background: var(--up);
  }
  .tb-HOLDING_EVENT {
    background: var(--warn);
  }
  .tb-CANDIDATE {
    background: var(--ink2);
  }
  .tb-INTEREST {
    background: var(--line2);
    color: var(--ink);
  }
  .okline {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .okdot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--ok);
  }

  .acts {
    display: flex;
    flex-wrap: wrap;
    gap: 12px;
  }

  .system {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 8px;
    font-size: var(--fs-13);
    color: var(--ink2);
    padding-bottom: 10px;
    border-bottom: 1px solid var(--line);
    margin-bottom: 16px;
  }

  .link {
    font-size: var(--fs-13);
    color: var(--ink);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .link:disabled {
    color: var(--ink3);
    text-decoration: none;
  }

  section + section,
  .ops + * {
    margin-top: 20px;
  }

  h3 {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 8px;
    font-size: var(--fs-14);
    font-weight: 600;
    color: var(--ink);
    margin-bottom: 8px;
  }

  .n {
    font-weight: 400;
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  ul {
    border-top: 1px solid var(--line);
  }

  .row {
    display: grid;
    gap: 4px;
    padding: 10px 0;
    border-bottom: 1px solid var(--line);
  }

  .hit {
    display: grid;
    gap: 2px;
    width: 100%;
    text-align: left;
    border-radius: var(--r-chip);
    transition: background var(--dur-hover) var(--ease);
  }

  .hit:not(:disabled):hover {
    background: var(--s2);
  }

  .hit.sub {
    grid-template-columns: auto minmax(0, 1fr);
    gap: 8px;
    padding: 6px 0;
  }

  .t {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 8px;
    font-size: var(--fs-14);
    color: var(--ink);
  }

  .kind {
    font-weight: 600;
  }

  /* 공시 호재 · 악재 · 중립(서버 판정만 — FILING · ADVERSE_FILING 줄, 없으면 그리지 않음). */
  .tone {
    padding: 0 7px;
    border-radius: 999px;
    font-size: var(--fs-12);
    font-weight: 600;
    line-height: 1.6;
  }

  .tone.GOOD {
    color: var(--up);
    background: var(--up-soft);
  }

  .tone.BAD {
    color: var(--down);
    background: var(--down-soft);
  }

  .tone.NEUTRAL {
    color: var(--ink2);
    background: var(--s3);
  }

  .who {
    overflow-wrap: anywhere;
  }

  .mk {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .fold {
    font-size: var(--fs-13);
    color: var(--ink);
  }

  .sev {
    font-size: var(--fs-12);
    font-weight: 600;
  }

  .at {
    margin-left: auto;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .d {
    font-size: var(--fs-13);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .more {
    justify-self: start;
    font-size: var(--fs-12);
    color: var(--ink2);
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .members {
    border-top: 0;
    padding-left: 12px;
    border-left: 1px solid var(--line);
  }

  .none {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .causes {
    border-top: 0;
    margin-bottom: 12px;
  }

  .cause {
    font-size: var(--fs-13);
    color: var(--ink);
    padding: 4px 0;
  }

  .warn-t {
    color: var(--ink);
  }

  /* 폰(아래 시트): ① 보유 보호를 맨 위로 올리고, 스크롤해도 맨 위에 붙는다. */
  @media (max-width: 760px) {
    .feed {
      display: flex;
      flex-direction: column;
    }

    .feed > * + * {
      margin-top: 16px;
    }

    .tier.pin {
      order: -1;
      position: sticky;
      top: 0;
      z-index: 1;
      background: var(--bg);
      padding-bottom: 4px;
    }

    .hit {
      min-height: 44px;
    }

    /* 정민님 10-26 폰 문법 — 보조 글 13px 하한, 펼치기 · 끄기 · 다시 켜기 · 주의 목록 · 관심 목록 단추는 손가락 크기(44px · 14px). */
    .feed {
      --fs-12: 13px;
    }

    .more,
    .link {
      display: inline-flex;
      align-items: center;
      min-height: 44px;
      font-size: 14px;
    }
  }
</style>
