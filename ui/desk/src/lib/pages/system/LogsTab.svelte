<script lang="ts">
  /**
   * 시스템 · 로그 — plan/UI.md §5.6 · §20 `ui.log_tail.v1` · TERDIEN 시안 SysLogs(10-19). 로그 파일이 바뀌면 서버가 끝부분(최근 줄 · 끝 64KB)을
   * 다시 읽어 게시하고 WS invalidate 로 알린다. 비밀 이름 뒤 값은 서버가 가린 채로 온다.
   * 화면이 하는 일: 프로세스 선택 · 찾기(보이는 줄 거르기) · 오류 줄 강조 · 오류만 · 자동 스크롤. 오류·경고 수 = 받은 꼬리 안 글자 모양 수(판정 아님).
   */
  import { demandTopics, desk } from '../../data/client.svelte';
  import { ago, kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Term from '../../widgets/Term.svelte';
  import TopicBody from '../brief/TopicBody.svelte';

  $effect(() => demandTopics('system-logs', ['systemLogs']));
  const topic = $derived(desk.systemLogs);

  let selected = $state<string | null>(null);
  let query = $state('');
  let follow = $state(true);
  let highlight = $state(true);
  let errorsOnly = $state(false);
  let box = $state<HTMLElement | null>(null);

  /** 오류·경고로 보이는 줄(글자 모양만 — 판정 아님). */
  const ERRORISH = /\b(ERROR|CRITICAL|FATAL|Traceback|panicked|exit=[1-9])/;
  const WARNISH = /\b(WARN|WARNING)\b/;
  /** 빠른 찾기 — 로그 글자(영어 원문)로 거르고, 단추 이름은 한국어. */
  const QUICK: readonly (readonly [string, string])[] = [
    ['ERROR', '오류'],
    ['WARN', '경고'],
    ['panicked', '비정상 종료'],
    ['reconnect', '재연결'],
  ];
  /** 서버 이름표가 옛 내부 용어인 로그 — 화면 이름. */
  const LOG_LABEL: Readonly<Record<string, string>> = { trade_runner: '옛 매매 러너' };
  const label = (l: { id: string; label: string }) => LOG_LABEL[l.id] ?? l.label;

  $effect(() => {
    // 새 줄이 오면 맨 아래로(자동 스크롤이 켜져 있을 때만).
    void topic.env?.snapshot_id;
    void selected;
    void errorsOnly;
    if (follow && box) box.scrollTop = box.scrollHeight;
  });
</script>

<TopicBody state={topic} topic="systemLogs">
  {#snippet skeleton()}<SkLines lines={14} />{/snippet}
  {#snippet children(env)}
    {@const d = env.data}
    {@const current = d.logs.find((l) => l.id === selected) ?? d.logs.find((l) => l.status === 'OK') ?? d.logs[0] ?? null}
    {@const all = (current?.lines ?? []).map((text, i) => ({ no: i + 1, text, err: ERRORISH.test(text), warn: WARNISH.test(text) }))}
    {@const lines = all.filter((l) => (!errorsOnly || l.err) && (!query || l.text.toLowerCase().includes(query.toLowerCase())))}
    {@const errN = all.filter((l) => l.err).length}
    {@const warnN = all.filter((l) => l.warn && !l.err).length}

    <p class="sum">
      <span class="dot {current?.status !== 'OK' ? '' : errN ? 'warn' : 'ok'}" aria-hidden="true"></span>
      <span>{current ? label(current) : '로그 없음'}</span>
      {#if current?.lines}<span class="part">꼬리 {all.length}줄 중 오류 <b class="m" class:wn={errN > 0}>{errN}</b> · 경고 <b class="m">{warnN}</b></span>{/if}
      {#if current?.modified_at}<span class="part">마지막 수정 <b class="m">{kstStamp(current.modified_at, now.ms)}</b> · {ago(current.modified_at, now.ms)}</span>{/if}
    </p>

    <div class="ctl">
      <div class="procs" role="group" aria-label="프로세스">
        {#each d.logs as l (l.id)}
          <button type="button" aria-pressed={current?.id === l.id} onclick={() => (selected = l.id)}><span class="dot {l.status === 'OK' ? 'ok' : ''}" aria-hidden="true"></span>{label(l)}</button>
        {/each}
      </div>
      {#if current?.lines}
        <div class="find">
          <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><circle cx="11" cy="11" r="7"></circle><path d="M20 20l-3.5-3.5"></path></svg>
          <label for="logfind" class="mu">찾기</label>
          <input id="logfind" type="search" bind:value={query} placeholder="종목 코드 · 낱말" />
        </div>
        <div class="quick">{#each QUICK as [q, name] (q)}<button type="button" class="qc" aria-pressed={query === q} onclick={() => (query = query === q ? '' : q)}>{name}</button>{/each}</div>
        <div class="toggles">
          <label><input type="checkbox" bind:checked={highlight} /> 오류 강조</label>
          <label><input type="checkbox" bind:checked={errorsOnly} /> 오류만</label>
          <label><input type="checkbox" bind:checked={follow} /> 자동 스크롤</label>
        </div>
      {/if}
    </div>

    {#if current}
      {#if current.lines === null}
        <p class="blank"><Term domain="status" code={current.status} /> — {current.blank_reason ?? '로그를 읽지 못함'}</p>
      {:else}
        <!-- 스크롤되는 로그 영역은 키보드로도 굴릴 수 있어야 한다(포커스 가능). -->
        <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
        <div class="tail" bind:this={box} tabindex="0" role="log" aria-label="{label(current)} 로그">
          {#each lines as l (l.no)}<div class="ln" class:err={highlight && l.err} class:warn={highlight && l.warn && !l.err}><span class="no">{l.no}</span><span class="tx">{l.text}</span></div>{/each}
          {#if lines.length === 0}<div class="ln"><span class="no"></span><span class="mu">일치 0{query ? ` · 찾기 "${query}"` : ''}</span></div>{/if}
        </div>
        <div class="foot">
          <span>표시 <span class="m">{lines.length}</span> / <span class="m">{all.length}</span></span>
          <span>최근 {d.line_cap}줄 · {d.masking}</span>
          <span>{follow ? '자동 스크롤 켜짐' : '자동 스크롤 멈춤'}</span>
        </div>
      {/if}
    {/if}
  {/snippet}
</TopicBody>

<style>
  .ctl {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px 16px;
    padding: 12px 0 10px;
  }
  .procs {
    display: inline-flex;
    flex-wrap: wrap;
    padding: 2px;
    border-radius: 7px;
    background: var(--s2);
  }
  .procs button {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 11px;
    border: 0;
    border-radius: 5px;
    background: none;
    font: inherit;
    font-size: 13px;
    color: var(--ink2);
    cursor: pointer;
    transition: background var(--dur-hover, 120ms) var(--ease, ease);
  }
  .procs button[aria-pressed='true'] {
    background: var(--s1);
    color: var(--ink);
    font-weight: 600;
    box-shadow: 0 1px 2px rgb(0 0 0 / 0.08);
  }
  .find {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 30px;
    padding: 0 10px;
    border: 1px solid var(--line2);
    border-radius: 6px;
    color: var(--ink3);
  }
  .find input {
    width: 180px;
    border: 0;
    background: none;
    font: inherit;
    color: var(--ink);
    outline: none;
  }
  .quick {
    display: flex;
    gap: 6px;
  }
  .qc {
    height: 26px;
    padding: 0 8px;
    border: 1px solid var(--line);
    border-radius: 5px;
    background: none;
    font: 12px var(--f-sans);
    color: var(--ink2);
    cursor: pointer;
  }
  .qc[aria-pressed='true'] {
    border-color: var(--ink2);
    color: var(--ink);
  }
  .toggles {
    display: flex;
    gap: 16px;
    margin-left: auto;
    font-size: 13px;
    color: var(--ink2);
  }
  .toggles label {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    cursor: pointer;
  }
  .tail {
    height: min(560px, 62vh);
    overflow: auto;
    border-top: 1px solid var(--line);
    border-bottom: 1px solid var(--line);
    background: var(--s1);
    font: 12.5px/1.65 var(--f-mono);
  }
  .ln {
    display: grid;
    grid-template-columns: 44px 1fr;
    gap: 12px;
    padding: 0 12px;
    color: var(--ink);
  }
  .ln:hover {
    background: var(--s2);
  }
  .ln.err {
    background: var(--up-soft, rgb(204 31 54 / 0.1));
  }
  .ln.warn {
    background: rgb(151 90 0 / 0.07);
  }
  .no {
    color: var(--ink3);
    text-align: right;
  }
  .tx {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .foot {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 20px;
    padding: 8px 0 0;
    font-size: 12px;
    color: var(--ink3);
  }
  @media (max-width: 760px) {
    .toggles {
      margin-left: 0;
    }
    .find input {
      width: 120px;
    }
  }
</style>
