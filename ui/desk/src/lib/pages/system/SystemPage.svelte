<script lang="ts">
  /**
   * 시스템 — plan/UI.md §5.6 · §16 `ui.runtime_health.v1`.
   * 상태 = 감독기 · 서비스 램프 행렬(각 칸은 자식 스냅샷·감독기 문서 값 그대로) · 시계 · 쓰기 임대 · 세대 · 전략 패키지.
   * 요청·알림 = 러너 경보 원장 + 셸의 조치 요청·경보(ui.safety.v1). 데이터 = §20 ui.data_health.v1(DataTab) · 로그 = §20 ui.log_tail.v1(LogsTab).
   * 램프 색은 서버 값의 참·거짓에 붙는 표시일 뿐이다(판정은 러너·감독기 문서가 한다). 모르는 값은 흐린 "?" + 사유.
   */
  import { NO_REASON, reasonText } from '../../blank';
  import { demandTopics, desk } from '../../data/client.svelte';
  import type { ServiceRow } from '../../data/runtime';
  import { ago, kstStamp } from '../../format';
  import { say } from '../../glossary';
  import { tabPath } from '../../nav';
  import { now } from '../../now.svelte';
  import CommandBar from '../../shell/CommandBar.svelte';
  import { adoptedDown, adoptedDownText } from '../../shell/serviceState';
  import { tip } from '../../shell/tooltip.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import ContractGap from '../../widgets/state/ContractGap.svelte';
  import Term from '../../widgets/Term.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import ValueView from '../brief/ValueView.svelte';
  import Section from '../auto/Section.svelte';
  import { sourceLine } from '../auto/view';
  import PageFrame from '../PageFrame.svelte';
  import Placeholder from '../Placeholder.svelte';
  import DataTab from './DataTab.svelte';
  import LogsTab from './LogsTab.svelte';
  import GapsTab from './GapsTab.svelte';
  import { SYSTEM } from './spec';

  let { tab }: { tab: string } = $props();

  const wired = $derived(tab === 'status' || tab === 'requests');
  $effect(() => (wired ? demandTopics('system-page', ['runtimeSystem']) : undefined));
  const topic = $derived(desk.runtimeSystem);
  const safety = $derived(desk.safety.env?.data ?? null);
  const spec = $derived(SYSTEM[tab]);

  const GAP_LABEL: Record<string, string> = {
    runtime_heartbeat: '러너 heartbeat 표',
    collector: '수집기 상태',
    execution_mode: '러너 실행 모드',
  };

  type Lamp = { label: string; value: boolean | null; good: boolean; tip: string | null };

  /** 램프 행렬 한 줄 — 칸 = 서버 참·거짓 값(good = 그 값이 참일 때 정상인가: 신규 위험 차단·결함은 거꾸로). */
  function lamps(s: ServiceRow): Lamp[] {
    return [
      // 맡은 실거래 집행의 미가동은 장애가 아니라 회색(꺼 둔 것이 정상일 수 있음) — 까닭은 툴팁.
      adoptedDown(s)
        ? { label: '실행', value: null, good: true, tip: adoptedDownText(s).text }
        : { label: '실행', value: s.supervisor?.running ?? null, good: true, tip: s.supervisor?.exit_code !== null && s.supervisor?.exit_code !== undefined ? `종료 코드 ${s.supervisor.exit_code}` : null },
      { label: '스냅샷 신선', value: s.supervisor ? !s.supervisor.health_stale : null, good: true, tip: s.supervisor?.last_snapshot_at ? `마지막 스냅샷 ${kstStamp(s.supervisor.last_snapshot_at, now.ms)}` : null },
      { label: '주문 실행기 연결', value: s.execution_connected, good: true, tip: null },
      { label: '브로커 진실', value: s.broker_truth_healthy, good: true, tip: null },
      { label: '호스트 안전 확인', value: s.host_safety_verified, good: true, tip: null },
      { label: '시계', value: s.clock?.healthy ?? null, good: true, tip: s.clock ? `시계 ${s.clock.status ?? '—'}${s.clock.sync_fault ? ` · ${s.clock.sync_fault}` : ''}` : null },
      { label: '신규 위험 차단', value: s.new_risk_blocked, good: false, tip: '참이면 새 진입을 받지 않는다(보호 청산은 계속)' },
      { label: '격리', value: s.fenced, good: false, tip: null },
    ];
  }

  function lampTone(l: Lamp): 'ok' | 'warn' | 'muted' {
    if (l.value === null) return 'muted';
    return l.value === l.good ? 'ok' : 'warn';
  }
</script>

<PageFrame page="system" {tab} tabHref={(t) => tabPath('system', t)}>
  {#if tab === 'data'}
    <DataTab />
  {:else if tab === 'logs'}
    <LogsTab />
  {:else if tab === 'gaps'}
    <GapsTab />
  {:else if !wired}
    <Placeholder {spec} />
  {:else}
    <TopicBody state={topic} topic="runtimeSystem">
      {#snippet skeleton()}<SkLines lines={10} />{/snippet}
      {#snippet children(env)}
        {@const d = env.data}
        {@const src = sourceLine(d.runtime_source)}
        <div class="page">
          <p class="source tone-{src.tone}" use:tip={src.tip}>러너 · {src.text}</p>

          {#if tab === 'status'}
            <Section id="sys-supervisor" title="감독기">
              {#if d.supervisors.length === 0}<p class="blank">러너 상태 폴더가 지정되지 않음</p>{/if}
              <ul class="rows">
                {#each d.supervisors as s (s.state_dir)}
                  <li>
                    <span class="mono dim">{s.state_dir}</span>
                    <span>
                      {#if s.phase}<Term domain="supervisorPhase" code={s.phase} />{:else}단계 값 없음{s.blank_reason || s.status !== 'OK' ? '' : ` — ${NO_REASON}`}{/if} · 문서 <Term domain="status" code={s.status} />
                      {#if s.observed_at} · {kstStamp(s.observed_at, now.ms)} ({ago(s.observed_at, now.ms)}){/if}
                      {#if s.pid !== null} · PID <span class="mono">{s.pid}</span>{/if}
                      {#if s.legacy_daemon_detected} · legacy 데몬 감지{/if}{#if s.legacy_autostart_detected} · legacy 자동 시작 감지{/if}{#if s.legacy_scan_incomplete} · legacy 검사 불완전{/if}
                      {#if s.fault} · 결함 {s.fault}{/if}
                    </span>
                    {#if s.blank_reason}<span class="reason">{s.blank_reason}</span>{/if}
                  </li>
                {/each}
              </ul>
            </Section>

            <Section id="sys-commands" title="운영 명령 — 플랫폼" meta={{ tone: 'muted', text: '허용·사유 = 러너 상태 그대로 · 누르면 확인' }}>
              <CommandBar scope="PLATFORM" owner="system-platform" />
            </Section>

            <Section id="sys-services" title="서비스 램프" meta={{ tone: 'muted', text: '칸 = 감독기·자식 스냅샷 값 그대로' }}>
              {#if d.services.length === 0}<p class="blank">게시된 서비스 문서 없음</p>{/if}
              <!-- 행마다 같은 사유(감독기 문서 지연 등)면 표 위에 한 번만(2026-10-11 D1). 다른 사유는 그 행에. -->
              {@const svcReasons = [...new Set(d.services.map((x) => x.blank_reason))]}
              {@const sharedReason = d.services.length > 1 && svcReasons.length === 1 ? svcReasons[0] : null}
              {#if sharedReason}<p class="blank">모든 서비스 — {sharedReason}</p>{/if}
              <div class="tbl-wrap">
                <table class="lamps">
                  <thead>
                    <tr><th>서비스</th><th>수명 상태</th>{#each ['실행', '스냅샷 신선', 'execd 연결', '브로커 진실', '호스트 안전 확인', '시계', '신규 위험 차단', '격리(fenced)'] as h (h)}<th>{h}</th>{/each}</tr>
                  </thead>
                  <tbody>
                    {#each d.services as s (s.state_dir + s.file)}
                      <tr>
                        <td><Term domain="service" code={s.service ?? s.file} />{#if s.blank_reason && !sharedReason}<span class="reason">{s.blank_reason}</span>{/if}</td>
                        <td><Term domain="lifecycle" code={s.lifecycle_state} empty="—" /></td>
                        {#each lamps(s) as l (l.label)}
                          <td><span class="lamp tone-{lampTone(l)}" use:tip={l.tip}>{l.value === null ? '?' : l.value ? '예' : '아니오'}</span></td>
                        {/each}
                      </tr>
                      {#if s.driver_stall}
                        <!-- execd 주행 연속 실패(2026-10-13 6시간 반 무경보) — 스냅샷 값 그대로, 멈춤이면 빨강. -->
                        <tr class="missing" class:stall={s.driver_stall.stalled}><td colspan="10"><span class="lamp tone-{s.driver_stall.stalled ? 'crit' : 'warn'}">{s.driver_stall.stalled ? '주행 멈춤' : '주행 실패'}</span> 연속 {s.driver_stall.failed_ticks}틱 · {kstStamp(new Date(s.driver_stall.since_unix_ns / 1e6).toISOString(), now.ms)}부터 · <span class="mono">{s.driver_stall.code}</span> <span class="dim">{s.driver_stall.detail}</span></td></tr>
                      {/if}
                      {#if s.missing && s.missing.length}
                        <tr class="missing"><td colspan="10">준비 안 된 조건 — {#each s.missing as m, i (m.condition)}{i > 0 ? ' · ' : ''}<Term domain="readiness" code={m.condition} /> <span class="dim">(<Term domain="readiness" code={m.reason} />{m.evidence ? ` · ${m.evidence}` : ''})</span>{/each}</td></tr>
                      {/if}
                    {/each}
                  </tbody>
                </table>
              </div>
            </Section>

            <Section id="sys-storage" title="러너 heartbeat · 쓰기 임대 · 스키마 세대" meta={d.execution_mode ? { tone: d.execution_mode.mode ? 'ok' : 'muted', text: d.execution_mode.mode ? `실행 모드 ${say('execMode', d.execution_mode.mode, d.execution_mode.mode)}(러너 게시)` : '실행 모드 값 없음', tip: d.execution_mode.mode ? d.execution_mode.blank_reason : reasonText(d.execution_mode.blank_reason) } : null}>
              <ul class="rows">
                {#each d.heartbeats ?? [] as h (h.state_dir)}
                  <li class:warn={h.status !== 'LIVE'}>
                    <span>
                      러너 heartbeat · {h.status === 'LIVE' ? '살아 있음' : h.status === 'STALE' ? '멈춤 의심' : say('status', h.status, h.status)}{#if h.sent_at}{` · ${kstStamp(h.sent_at, now.ms)} (${h.age_sec !== null ? `${h.age_sec}초 전` : ago(h.sent_at, now.ms)})`}{/if}{#if h.execution_mode}{' · '}<Term domain="execMode" code={h.execution_mode} />{/if}{#if h.phase}{' · '}<Term domain="lifecycle" code={h.phase} />{/if}{#if h.sequence !== null}{' · 순번 '}<span class="mono">{h.sequence}</span>{/if}{#if h.pid !== null}{' · PID '}<span class="mono">{h.pid}</span>{/if}
                    </span>
                    {#if h.blank_reason}<span class="reason">{h.blank_reason}</span>{/if}
                  </li>
                {/each}
                {#each d.leases as l (l.state_dir + l.db)}
                  <li><span class="mono">{l.db}</span> · <Term domain="service" code={l.writer} /> · PID <span class="mono">{l.pid}</span> · heartbeat {l.heartbeat_at ? `${kstStamp(l.heartbeat_at, now.ms)} (${ago(l.heartbeat_at, now.ms)})` : '—'}</li>
                {/each}
                {#each d.generations as g (g.state_dir + g.db)}
                  <li><span class="mono">{g.db}</span> · 세대 {g.generation ?? '—'} / 기대 {g.expected_generation} · <Term domain="status" code={g.status} />{#if g.blank_reason}<span class="reason">{g.blank_reason}</span>{/if}</li>
                {/each}
              </ul>
            </Section>

            <Section id="sys-packages" title="전략 패키지" meta={d.packages.active_revision !== null ? { tone: 'muted', text: `활성 배포 세트 개정 ${d.packages.active_revision}` } : null}>
              {#if d.packages.blank_reason}<p class="blank">{d.packages.blank_reason}</p>{/if}
              <ul class="rows">
                {#each d.packages.members as m (m.state_dir + m.strategy_id)}
                  <li use:tip={`패키지 ${m.package_id}`}>{say('strategy', m.strategy_id, m.strategy_id)} <span class="dim">{m.version ?? (d.packages.blank_reason ? '버전 값 없음' : `버전 값 없음 — ${NO_REASON}`)}</span> · <Term domain="deploymentState" code={m.runtime_state} /></li>
                {/each}
              </ul>
            </Section>

            <div class="gaps">
              {#each d.gaps as g (g.field)}<ContractGap field={GAP_LABEL[g.field] ?? g.field} reason={g.reason} compact />{/each}
            </div>
          {:else}
            <Section id="sys-alerts" title="러너 경보" meta={{ tone: 'muted', text: `${d.alerts.length}건 · 마지막 발생 늦은 순` }}>
              {#if d.alerts.length === 0}<p class="blank">러너 경보 원장에 기록 없음</p>{/if}
              <ul class="rows">
                {#each d.alerts as a (a.state_dir + a.alert_id)}
                  <li>
                    <span><Term domain="alertSeverity" code={a.severity} /> · <Term domain="alertState" code={a.state} /> · {a.count}회 · 처음 {a.first_seen ? kstStamp(a.first_seen, now.minute) : '—'} · 마지막 {a.last_seen ? kstStamp(a.last_seen, now.minute) : '—'}</span>
                    <details><summary use:tip={`경보 ${a.alert_id}`}>근거</summary><ValueView value={a.evidence} /></details>
                  </li>
                {/each}
              </ul>
            </Section>
            <Section id="sys-requests" title="조치 요청 · 셸 경보" meta={{ tone: 'muted', text: '원천 · 표면 안전 모델' }}>
              {#if safety}
                <ul class="rows">
                  {#each safety.owner_requests?.items ?? [] as r, i (r.id ?? i)}
                    <li>{r.title ?? '제목 없음'} · <Term domain="severity" code={r.severity} empty="—" />{#if r.since} · {kstStamp(r.since, now.minute)}{/if}</li>
                  {/each}
                  {#each safety.alerts as a (a.id ?? a.code)}
                    <li><Term domain="alert" code={a.code} /> · {a.detail ?? ''}</li>
                  {/each}
                </ul>
                {#if (safety.owner_requests?.items.length ?? 0) === 0 && safety.alerts.length === 0}<p class="blank">조치 요청·셸 경보 없음</p>{/if}
                {#if safety.owner_requests?.blank_reason}<p class="blank">{safety.owner_requests.blank_reason}</p>{/if}
              {:else}
                <p class="blank">셸 안전 모델을 아직 받지 못함</p>
              {/if}
            </Section>
          {/if}
        </div>
      {/snippet}
    </TopicBody>
  {/if}
</PageFrame>

<style>
  .page {
    display: grid;
    gap: var(--sp-32);
    min-width: 0;
  }

  .source {
    font-size: var(--fs-14);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  .source.tone-warn {
    color: var(--ink);
  }

  .rows {
    display: grid;
    gap: 8px;
    padding: 0;
    margin: 0;
    list-style: none;
    font-size: var(--fs-14);
    color: var(--ink2);
    overflow-wrap: anywhere;
  }

  /* 한 행 = 글줄(인라인 조각이 한 줄로 흐른다 — 격자로 두면 " · " 조각마다 줄이 갈라진다), 사유만 아래 줄. */
  .rows li {
    display: block;
  }

  .rows li > .mono.dim:first-child {
    display: block;
  }

  .reason {
    display: block;
    font-size: var(--fs-12);
    color: var(--ink3);
  }

  .rows li.warn {
    color: var(--ink);
  }

  .dim,
  .blank {
    font-size: var(--fs-13);
    color: var(--ink3);
  }

  .tbl-wrap {
    overflow-x: auto;
  }

  .lamps {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--fs-13);
  }

  .lamps th {
    padding: 0 10px 8px 0;
    font-size: var(--fs-12);
    font-weight: 500;
    color: var(--ink3);
    text-align: left;
  }

  .lamps td {
    padding: 8px 10px 8px 0;
    border-top: 1px solid var(--line);
    vertical-align: top;
  }

  .lamp::before {
    content: '';
    display: inline-block;
    width: 7px;
    height: 7px;
    margin-right: 6px;
    border-radius: 50%;
    background: var(--ink3);
    vertical-align: 1px;
  }

  .lamp.tone-ok::before {
    background: var(--ok);
  }

  .lamp.tone-warn {
    color: var(--ink);
  }

  .lamp.tone-warn::before {
    background: var(--warn);
  }

  .lamp.tone-muted {
    color: var(--ink3);
  }

  .lamp.tone-crit {
    color: var(--crit);
    font-weight: 600;
  }

  .lamp.tone-crit::before {
    background: var(--crit);
  }

  .missing.stall td {
    color: var(--crit);
  }

  .missing td {
    border-top: 0;
    padding-top: 0;
    font-size: var(--fs-12);
    color: var(--ink2);
  }

  .gaps {
    display: grid;
    gap: 2px;
  }

  details summary {
    cursor: pointer;
    font-size: var(--fs-12);
    color: var(--ink3);
  }
</style>
