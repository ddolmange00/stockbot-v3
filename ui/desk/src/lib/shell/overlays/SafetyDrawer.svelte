<script lang="ts">
  /**
   * 운용 상태 드로어(P-10) — ui.safety.v1(셸) + 시장 세션 ui.market_session.v1(거래소 달력, 셸) + §16 ui.runtime_health.v1(Rust 러너 ·
   * execd · 감독기 · 시계 · 임대). 진입 정지 · KILL · 러너 heartbeat 는 러너 runtime.sqlite 원천(서버 safety::apply_runtime) — 계좌별 줄을 그대로.
   * 드로어가 열려 있는 동안 러너 원천 시스템 주제를 요구한다. 명령 = 주문 계좌(모의 · 실거래)마다 자동매매 스위치(AutoSwitch, 정민님
   * 2026-10-21) + 플랫폼 CommandBar(종료 절차 · 정지, 누르면 P-11) + 명령 기록(이 세션의 영수증 + 서버 원장 최신 20).
   */
  import { orderCapabilityNote } from '../orderCapability';
  import { NO_REASON, reasonText } from '../../blank';
  import { demandTopics, desk, retryTopic } from '../../data/client.svelte';
  import Term from '../../widgets/Term.svelte';
  import { adoptedDown, adoptedDownText } from '../serviceState';
  import { faultText } from '../processCaution';
  import { say } from '../../glossary';
  import { tip } from '../tooltip.svelte';
  import { ago, kstStamp, seconds } from '../../format';
  import { now } from '../../now.svelte';
  import ErrorState from '../../widgets/state/ErrorState.svelte';
  import Skeleton from '../../widgets/state/Skeleton.svelte';
  import Drawer from '../Drawer.svelte';
  import type { OverlayEntry } from '../overlay.svelte';
  import { commandDesk } from '../../data/commands.svelte';
  import type { Receipt } from '../../data/commands';
  import AutoSwitch from '../AutoSwitch.svelte';
  import CommandBar from '../CommandBar.svelte';
  import CommandReceipt from '../CommandReceipt.svelte';
  import { sessionRow } from '../../data/marketSession';
  import { describeError } from '../../data/protocol';
  import { sessionLine } from '../session';
  import { viewport } from '../viewport.svelte';
  import { systemWords } from '../../pages/system/words';

  $effect(() => commandDesk.demand('p10-switches'));
  const cmdData = $derived(
    commandDesk.state.kind === 'ready' ? commandDesk.state.env.data : commandDesk.state.kind === 'error' ? (commandDesk.state.env?.data ?? null) : null,
  );
  /** 주문 계좌(서버 순서 — 모의 먼저, 그다음 실거래) — 계좌마다 자동매매 스위치 하나. */
  // 실거래 계좌 스위치는 실계좌 화면에만(정민님 10-25) — 여기는 모의 계좌만.
  const switchIds = $derived(cmdData?.order_accounts.filter((o) => o.lane !== 'LIVE').map((o) => o.account_id) ?? []);

  /** 이 세션의 영수증(서버 기록에 아직 없는 것) + 서버 원장 기록(human.sqlite 최신 20). */
  const history = $derived.by((): Receipt[] => {
    const recent = commandDesk.state.kind === 'ready' ? commandDesk.state.env.data.recent : [];
    const known = new Set(recent.map((r) => r.command_id));
    return [...commandDesk.session.filter((r) => !known.has(r.command_id)), ...recent];
  });

  let { entry }: { entry: OverlayEntry } = $props();

  $effect(() => demandTopics('p10-safety', ['runtimeSystem']));
  const rt = $derived(desk.runtimeSystem.env?.data ?? null);

  const ROWS = ['모드', 'env', '주문 능력', '러너', '진입', 'KILL', '대기 제어 요청', '표면 스냅샷', '시장 세션'];
  const safety = $derived(desk.safety);
  const d = $derived(safety.env?.data ?? null);
  const marketSession = $derived(desk.marketSession);
  const sessionLines = $derived.by(() => {
    const ms = marketSession.env?.data;
    if (!ms) return null;
    return (['KR', 'US'] as const).map((m) => sessionLine(m, sessionRow(ms, m), now.ms));
  });

  /** null 이면 '값 없음' + 서버 사유 — `beside` = 같은 줄이 그 사유를 바로 뒤에 이미 적는다(되풀이하지 않음). */
  function yesNo(v: boolean | null, yes: string, no: string, reason: string | null = null, beside = false): string {
    if (v !== null) return v ? yes : no;
    return beside && reason ? '값 없음' : `값 없음 — ${reasonText(reason)}`;
  }

  const MARKET_WORD: Record<string, string> = { KR: '국장', US: '미장' };
  /** 실행 장소 말(서버 venue_kind) — 주문 계좌는 붙이지 않는다. */
  const VENUE_WORD: Record<string, string> = {
    SHADOW: '퇴역한 Shadow 장부',
    KIS_PAPER: '모의투자',
    LIMITED_LIVE: '실거래',
    PRODUCTION_LIVE: '실거래',
    LIVE_DRY_RUN: '실거래 시험',
    UNKNOWN: '실행 장소 미확인',
  };
  function venueWord(kind: string | null): string {
    return kind === null ? '장소 값 없음' : (VENUE_WORD[kind] ?? kind);
  }
  /** 러너 맥박의 실행 장소 — 맥박의 SHADOW 는 러너 실행 모드 이름(주문은 KIS 모의계좌, 용어집 mode.SHADOW)이지 퇴역한 Shadow 장부
   *  계좌가 아니다(10-26 폰 점검: "러너 기록(퇴역한 Shadow 장부)"). */
  function heartbeatVenue(kind: string | null): string {
    return kind === 'SHADOW' ? say('mode', kind) : venueWord(kind);
  }
  /**
   * 주문 능력 — 러너가 원천이면(mode_source RUST_RUNTIME) 러너 맥박의 broker_write_capable(자동매매 화면 '주문 권한'과 같은 값).
   * order_capability 는 구 수집 작업 설정값이라 툴팁으로만(10-26 폰 점검: 러너가 모의계좌로 주문하는데 "주문 불가 — 섀도 — 읽기 전용").
   */
  const orderAbility = $derived.by((): { text: string; note: string } | null => {
    if (!d) return null;
    const legacy = `${say('capability', d.order_capability)}${d.order_capability_reason ? ` — ${say('capability', d.order_capability_reason)}` : ''}`;
    const source = orderCapabilityNote(d).source;
    if (d.mode_source === 'RUST_RUNTIME' && d.runner && d.runner.broker_write_capable !== null) {
      return { text: d.runner.broker_write_capable ? '주문 권한 있음' : '주문 권한 없음', note: `러너 맥박 기준 · ${source}: ${legacy}` };
    }
    return { text: legacy, note: source };
  });
  function accountLabel(a: { market: string | null; account_id: string; order_account: boolean | null; venue_kind: string | null }): string {
    const venue = a.order_account === false ? `(${venueWord(a.venue_kind)})` : '';
    return `${a.market ? (MARKET_WORD[a.market] ?? a.market) : '시장 값 없음'} ${a.account_id}${venue}`;
  }
  function scopeWord(scope: string | null): string {
    return scope === 'ORDER_ACCOUNTS' ? '주문 계좌 기준 ' : '';
  }
  /** 쓰기 임대의 DB 파일 → 화면 말(파일 이름은 보이지 않는다). */
  const DB_WORD: Readonly<Record<string, string>> = { 'runtime.sqlite': '러너 DB', 'execution.sqlite': '집행 DB', runtime: '러너 DB', execution: '집행 DB' };
</script>

<Drawer {entry} title="운용 상태">
  {#snippet subtitle()}
    {#if d}
      <span class="sum">{say('mode', d.mode, '모드 —')} · 진입 {d.entry ? yesNo(d.entry.paused, '정지', '개방', d.entry.blank_reason, true) : '—'} · KILL {d.kill ? yesNo(d.kill.active, '활성', '해제', d.kill.blank_reason, true) : '—'} · {orderAbility?.text ?? '주문 능력 —'}</span>
    {/if}
    {#if safety.env}<span class="gen">{kstStamp(safety.env.generated_at, now.ms)}</span>{/if}
  {/snippet}

  {#if safety.kind === 'error'}
    <div class="err"><ErrorState error={safety.error} retryAt={safety.retryAt} onretry={() => retryTopic('safety')} /></div>
  {/if}

  {#if !d}
    {#if safety.kind !== 'error'}
      <!-- 로딩 골격 = 값이 들어갈 표와 같은 행·같은 라벨(§4.6) -->
      <dl class="kv" aria-busy="true">
        {#each ROWS as label (label)}
          <div><dt>{label}</dt><dd><Skeleton width="60%" height="14px" /></dd></div>
        {/each}
      </dl>
    {/if}
  {:else}
    <h3 class="rt-h first">안전</h3>
    <dl class="kv">
      <div><dt>모드</dt><dd>{say('mode', d.mode)}</dd></div>
      <div><dt>주문 능력</dt><dd use:tip={viewport.narrow ? (orderAbility?.note ?? null) : null}>{orderAbility?.text ?? '—'}{#if !viewport.narrow && orderAbility}<span class="r">{' — '}{orderAbility.note}</span>{/if}</dd></div>
      <div>
        <dt>러너</dt>
        <dd>
          {#if d.runner}
            {yesNo(d.runner.alive, '가동', '정지', d.runner.blank_reason, true)}
            · 맥박 {d.runner.heartbeat_age_sec !== null ? `${seconds(d.runner.heartbeat_age_sec)} 전` : '—'} · 감시 {say('status', d.runner.watchdog_verdict)}
            · 점검 {#if d.runner.last_check_at}{kstStamp(d.runner.last_check_at, now.ms)} ({ago(d.runner.last_check_at, now.ms)}){:else}—{/if}
            {#if d.runner.blank_reason}<span class="r">{' — '}{d.runner.blank_reason}</span>{/if}
            {#each d.runner.heartbeats as h (h.state_dir)}
              <span class="sl">러너 기록{#if h.venue_kind}({heartbeatVenue(h.venue_kind)}){/if} {say('status', h.status)}{#if h.sent_at}{' · '}{kstStamp(h.sent_at, now.ms)} ({ago(h.sent_at, now.ms)}){/if}{#if h.phase}{' · '}{say('lifecycle', h.phase)}{/if}{#if h.blank_reason}<span class="r">{' — '}{h.blank_reason}</span>{/if}</span>
            {/each}
          {:else}—{/if}
        </dd>
      </div>
      <div>
        <dt>진입</dt>
        <dd>
          {#if d.entry}
            {scopeWord(d.entry.scope)}{yesNo(d.entry.paused, '정지', '개방', d.entry.blank_reason, true)}
            {#if d.entry.reason}<span class="r">{' — '}{d.entry.reason}</span>{/if}
            {#if d.entry.since}<span class="r">{' · '}{kstStamp(d.entry.since, now.ms)}부터</span>{/if}
            {#if d.entry.blank_reason}<span class="r">{' — '}{d.entry.blank_reason}</span>{/if}
            {#each d.entry.accounts as a (`${a.state_dir}:${a.account_id}`)}
              <span class="sl">{accountLabel(a)} · {yesNo(a.paused, '정지', '개방', a.blank_reason)}{#if a.state === 'UNREADABLE'}{' · '}<Term domain="killState" code={a.state} />{/if}{#if a.updated_at}<span class="r">{' · 기록 '}{kstStamp(a.updated_at, now.ms)}</span>{/if}</span>
            {/each}
            {#each d.entry.other_venues as v (v.venue_kind)}
              <span class="sl r">{venueWord(v.venue_kind)} 계좌 {v.account_ids.join(', ')} · {yesNo(v.on, '정지', '개방')}(머리 값과 별개)</span>
            {/each}
          {:else}—{/if}
        </dd>
      </div>
      <div>
        <dt>KILL</dt>
        <dd>
          {#if d.kill}
            {scopeWord(d.kill.scope)}{yesNo(d.kill.active, '활성', '비활성', d.kill.blank_reason, true)}
            {#if d.kill.reason}{@const w = systemWords(d.kill.reason)}<span class="r" use:tip={w.raw}>{' — '}{w.text}</span>{/if}
            {#if d.kill.blank_reason}<span class="r">{' — '}{d.kill.blank_reason}</span>{/if}
            {#each d.kill.accounts as a (`${a.state_dir}:${a.account_id}`)}
              <!-- 기록 없음(ABSENT)의 서버 설명은 상태 말을 되풀이해 툴팁으로(10-26 폰 점검: "기록 없음 — 킬 기록 없음 — …") -->
              <span class="sl" use:tip={a.state === 'ABSENT' ? a.blank_reason : null}>{accountLabel(a)} · <Term domain="killState" code={a.state} />{#if a.reason}{@const w = systemWords(a.reason)}<span class="r" use:tip={w.raw}>{' — '}{w.text}</span>{/if}{#if a.engaged_at}<span class="r">{' · '}{kstStamp(a.engaged_at, now.ms)}</span>{/if}{#if a.blank_reason && a.state !== 'ABSENT'}<span class="r">{' — '}{a.blank_reason}</span>{/if}</span>
            {/each}
            {#each d.kill.other_venues as v (v.venue_kind)}
              <span class="sl r">{venueWord(v.venue_kind)} 계좌 {v.account_ids.join(', ')} · {yesNo(v.on, '활성', '비활성')}(머리 값과 별개)</span>
            {/each}
          {:else}—{/if}
        </dd>
      </div>
      <div><dt>대기 제어 요청</dt><dd class="tnum">{d.pending_control_requests ?? '—'}</dd></div>
      <div>
        <dt>표면 스냅샷</dt>
        <dd>
          {#if d.surface_snapshot}
            {say('status', d.surface_snapshot.status)}
            {#if d.surface_snapshot.as_of}· 기준 {kstStamp(d.surface_snapshot.as_of, now.ms)} ({ago(d.surface_snapshot.as_of, now.ms)}){/if}
          {:else}—{/if}
        </dd>
      </div>
      <div>
        <dt>시장 세션</dt>
        <dd>
          {#if sessionLines}
            {#each sessionLines as line, i (i)}<span class="sl">{line}</span>{/each}
          {:else if marketSession.kind === 'error'}
            <span class="r">세션 조회 실패 — {describeError(marketSession.error)}</span>
          {:else}—{/if}
        </dd>
      </div>
    </dl>
    {#if d.blank_reason}<p class="blank">빈 값 사유 — {d.blank_reason}</p>{/if}
  {/if}

  {#if rt}
    <h3 class="rt-h">러너 · 감독</h3>
    {#if rt.runtime_source.status !== 'READY'}<p class="blank"><Term domain="runtimeSource" code={rt.runtime_source.status} /> — {reasonText(rt.runtime_source.blank_reason)}</p>{/if}
    <dl class="kv">
      {#each rt.supervisors as s (s.state_dir)}
        <div>
          <dt>감독기</dt>
          <dd>
            {#if s.phase}<Term domain="supervisorPhase" code={s.phase} />{:else}—{/if} · 기록 {say('status', s.status)}
            {#if s.observed_at}· {kstStamp(s.observed_at, now.ms)} ({ago(s.observed_at, now.ms)}){/if}
            {#if s.legacy_daemon_detected}· 옛 매매 데몬 감지{/if}
            {#if s.blank_reason}<span class="r">{' — '}{s.blank_reason}</span>{/if}
          </dd>
        </div>
      {/each}
      {#each rt.services as sv (sv.state_dir + sv.file)}
        <div>
          <dt><Term domain="service" code={sv.service ?? sv.file} /></dt>
          <dd>
            {#if adoptedDown(sv)}
              {@const down = adoptedDownText(sv)}
              <span class="r" use:tip={down.tip}>{down.text}</span>
            {:else}
            <!-- 준비 조건이 없는 자식(서버가 수명 단계를 사유와 함께 비움)은 실행 여부만 — 기동(STARTING)이 정상 가동이다. -->
            {#if sv.lifecycle_state || !sv.lifecycle_state_blank_reason}<Term domain="lifecycle" code={sv.lifecycle_state} empty="수명 상태 없음" /> · {/if}{sv.supervisor?.running === true ? '실행 중' : sv.supervisor?.running === false ? '멈춤' : sv.supervisor === null ? `감독기 기록 없음${sv.blank_reason || sv.fault ? '' : ` — ${NO_REASON}`}` : `실행 여부 값 없음${sv.supervisor.fault ? ` — ${faultText(sv.supervisor.fault, sv.supervisor.restarts ?? null)}` : sv.blank_reason || sv.fault ? '' : ` — ${NO_REASON}`}`}
            {#if sv.clock}· 시계 <Term domain="clock" code={sv.clock.status} />{/if}
            {#if sv.new_risk_blocked === true}· 신규 위험 차단{/if}
            {#if sv.broker_write_capable === false}· 브로커 쓰기 없음{/if}
            {#if sv.fault}<span class="r">{' — '}{faultText(sv.fault, sv.supervisor?.restarts ?? null)}</span>{/if}
            {#if sv.blank_reason}<span class="r">{' — '}{sv.blank_reason}</span>{/if}
            {/if}
          </dd>
        </div>
      {/each}
      {#each rt.leases as l (l.state_dir + l.db)}
        <div><dt>쓰기 임대</dt><dd>{DB_WORD[l.db] ?? '상태 DB'} · <Term domain="service" code={l.writer} /> · 맥박 {l.heartbeat_at ? `${kstStamp(l.heartbeat_at, now.ms)} (${ago(l.heartbeat_at, now.ms)})` : '—'}</dd></div>
      {/each}
    </dl>
  {/if}

  <h3 class="rt-h">자동매매</h3>
  {#each switchIds as id (id)}
    <AutoSwitch accountId={id} showMarket />
  {:else}
    {#if cmdData}<p class="blank">주문 계좌 없음 — {cmdData.order_accounts_blank_reason ?? '배포가 모의 · 실거래 계좌를 선언하지 않음'}</p>{/if}
  {/each}

  <h3 class="rt-h">명령</h3>
  <h4 class="cmd-h">플랫폼(러너 스택 전체)</h4>
  <CommandBar scope="PLATFORM" owner="p10-PLATFORM" />

  <h3 class="rt-h">명령 기록</h3>
  {#if commandDesk.state.kind === 'ready' && commandDesk.state.env.data.reason_log && (commandDesk.state.env.data.reason_log.status === 'DEFECTS' || commandDesk.state.env.data.reason_log.status === 'UNREADABLE')}
    {@const log = commandDesk.state.env.data.reason_log}
    <p class="blank">{log.blank_reason ?? '사유 기록 이상'}{#each log.defects as d (d.line)} · {d.line}줄: {d.reason}{/each}</p>
  {/if}
  {#if history.length === 0}
    <p class="blank">{commandDesk.state.kind === 'ready' ? (commandDesk.state.env.data.recent_blank_reason ?? '명령 기록 없음') : '명령 기록을 아직 받지 못함'}</p>
  {/if}
  {#each history as r (r.command_id)}
    <CommandReceipt receipt={r} compact />
  {/each}
</Drawer>

<style>
  .err {
    margin-bottom: 16px;
  }

  .kv {
    display: grid;
    margin: 0;
    border-top: 1px solid var(--line);
  }

  .kv div {
    display: grid;
    grid-template-columns: 104px minmax(0, 1fr);
    align-items: center;
    gap: 12px;
    padding: 5px 0;
    border-bottom: 1px solid var(--line);
    font-size: var(--fs-13);
  }

  dt {
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .sum {
    color: var(--ink);
    font-weight: 600;
  }

  .gen {
    margin-left: 8px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  dd {
    margin: 0;
    color: var(--ink);
    overflow-wrap: anywhere;
  }

  .r {
    color: var(--ink2);
  }

  .sl {
    display: block;
  }

  .blank {
    margin-top: 8px;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .cmd-h {
    margin: 10px 0 4px;
    font-size: var(--fs-12);
    font-weight: 600;
    color: var(--ink2);
  }

  .rt-h {
    margin: 16px 0 4px;
    font-size: var(--fs-13);
    font-weight: 600;
    color: var(--ink);
  }

  .rt-h.first {
    margin-top: 0;
  }

  /* 폰(정민님 10-26 폰 문법) — 104px 이름 칸 표를 이름 위 · 값 아래 한 칸으로, 글자 13px 하한, 소제목 16px.
     자동매매 스위치 · 플랫폼 명령 · 명령 기록(확인 · 거부 문구)은 그 부품 그대로 — 여기서는 칸 배치만 바꾼다. */
  @media (max-width: 760px) {
    .kv div {
      grid-template-columns: minmax(0, 1fr);
      align-items: start;
      gap: 2px;
      padding: 10px 0;
      font-size: 15px;
    }

    dt,
    .gen,
    .blank,
    .cmd-h {
      font-size: 13px;
    }

    .sum {
      font-size: 15px;
    }

    .sl {
      margin-top: 4px;
      font-size: 14px;
    }

    .rt-h {
      margin-top: 22px;
      font-size: 16px;
    }
  }
</style>
