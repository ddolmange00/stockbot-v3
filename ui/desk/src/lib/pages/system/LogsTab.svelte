<script lang="ts">
  /**
   * 시스템 · 로그 — plan/UI.md §5.6 · §20 `ui.log_tail.v1` · TERDIEN 시안 SysLogs(10-19). 로그 파일이 바뀌면 서버가 끝부분(최근 줄 · 끝 64KB)을
   * 다시 읽어 게시하고 WS invalidate 로 알린다. 비밀 이름 뒤 값은 서버가 가린 채로 온다.
   * 화면이 하는 일: 프로세스 선택 · 찾기(보이는 줄 거르기) · 오류 줄 강조 · 오류만 · 자동 스크롤. 오류·경고 수 = 받은 꼬리 안 글자 모양 수(판정 아님).
   * 처음 여는 로그 = 읽은 로그 가운데 마지막 수정이 가장 늦은 것(`latestLog` — 41일 전 디스코드 표면을 먼저 열던 것, 10-27).
   * 폰(≤ 760px, 10-27 폰 문법 — 정민님 "저런느낌좋아", 꼬리 118줄의 JSON 원문이 페이지를 44,000px 로 늘리던 것): 요약 = 숫자 칸 한 줄
   * (오류 · 경고 · 마지막 기록), 줄은 최근 것부터 날짜 머리 밑에 한 줄 한 행(시각 · 오류/경고 | 내용 두 줄까지 — `logLines.ts`), 앞 20줄 +
   * [더 보기] 50줄씩, 누르면 시트에 원문 전체. 최근 줄이 맨 위라 자동 스크롤 · 오류 강조 단추는 폰에 두지 않는다(오류 줄은 늘 표시).
   * 누르는 자리 44px · 입력 16px.
   */
  import { demandTopics, desk } from '../../data/client.svelte';
  import { ago, kstDay, kstStamp } from '../../format';
  import { now } from '../../now.svelte';
  import Sheet from '../../shell/Sheet.svelte';
  import PhoneHead from '../../widgets/PhoneHead.svelte';
  import { groupRunsBy, moreLabel, nextShown } from '../../widgets/phoneList';
  import PhoneMore from '../../widgets/PhoneMore.svelte';
  import PhoneStats from '../../widgets/PhoneStats.svelte';
  import SkLines from '../../widgets/skeleton/SkLines.svelte';
  import Term from '../../widgets/Term.svelte';
  import TopicBody from '../brief/TopicBody.svelte';
  import { viewport } from '../../shell/viewport.svelte';
  import { dayHead } from '../auto/ledgerPhone';
  import { latestLog, parseLogLine, type LogLine } from './logLines';

  $effect(() => demandTopics('system-logs', ['systemLogs']));
  const topic = $derived(desk.systemLogs);

  let selected = $state<string | null>(null);
  let query = $state('');
  let follow = $state(true);
  let highlight = $state(true);
  let errorsOnly = $state(false);
  let box = $state<HTMLElement | null>(null);

  /** 빠른 찾기 — 로그 글자(영어 원문)로 거르고, 단추 이름은 한국어. */
  const QUICK: readonly (readonly [string, string])[] = [
    ['ERROR', '오류'],
    ['WARN', '경고'],
    ['panicked', '비정상 종료'],
    ['reconnect', '재연결'],
  ];

  const phone = $derived(viewport.narrow);

  $effect(() => {
    // 새 줄이 오면 맨 아래로(자동 스크롤이 켜져 있을 때만 — 데스크 폭의 굴러가는 상자. 폰은 최근 줄이 맨 위).
    void topic.env?.snapshot_id;
    void selected;
    void errorsOnly;
    if (phone || !follow || !box) return;
    box.scrollTop = box.scrollHeight;
  });

  // ── 폰: 최근 줄부터 앞 20줄 + [더 보기] 50줄씩 · 원문 시트 ──
  const PFIRST = 20;
  const PSTEP = 50;
  let plimit = $state(PFIRST);
  $effect(() => {
    void selected;
    void errorsOnly;
    void query;
    plimit = PFIRST;
  });
  /** 줄의 날짜 머리 열쇠 — 시간대가 적힌 시각은 KST 날짜, 시간대 없는 시각은 적힌 날짜, 시각이 없으면 ''(머리 없음). */
  const dayKey = (l: LogLine) => (l.at ? kstDay(Date.parse(l.at)) : l.wall ? l.wall.slice(0, 10) : '');
  /** 줄의 시각 글자 — 날짜는 머리가 말하므로 시각만(KST), 시간대 없는 시각은 적힌 그대로. */
  const timeOf = (l: LogLine) => (l.at ? kstStamp(l.at, Date.parse(l.at)) : l.wall ? l.wall.slice(11) : null);
  let rawLine = $state.raw<LogLine | null>(null);
  let rawOpen = $state(false);
  function openRaw(l: LogLine) {
    rawLine = l;
    rawOpen = true;
  }
</script>

{#snippet rawHead()}<h2 class="raw-h">{rawLine ? `${rawLine.no}번째 줄` : '로그 줄'}</h2>{/snippet}

<TopicBody state={topic} topic="systemLogs">
  {#snippet skeleton()}<SkLines lines={14} />{/snippet}
  {#snippet children(env)}
    {@const d = env.data}
    {@const current = d.logs.find((l) => l.id === selected) ?? latestLog(d.logs)}
    {@const all = (current?.lines ?? []).map((text, i) => parseLogLine(text, i + 1))}
    {@const lines = all.filter((l) => (!errorsOnly || l.err) && (!query || l.text.toLowerCase().includes(query.toLowerCase())))}
    {@const errN = all.filter((l) => l.err).length}
    {@const warnN = all.filter((l) => l.warn && !l.err).length}

    {#if phone}
      <!-- 폰 요약 = 숫자 칸 한 줄(어느 로그인지는 아래 고르기 줄이 말한다). -->
      {#if current?.lines}
        <PhoneStats
          label="{current.label} 요약"
          stats={[
            { label: '오류', value: String(errN), hint: `꼬리 ${all.length}줄 안 글자 모양 수` },
            { label: '경고', value: String(warnN) },
            current.modified_at ? { label: '마지막 기록', value: ago(current.modified_at, now.ms), hint: kstStamp(current.modified_at, now.ms) } : { label: '마지막 기록', value: null, why: '시각 없음' },
          ]}
        />
      {/if}
    {:else}
    <p class="sum">
      <span class="dot {current?.status !== 'OK' ? '' : errN ? 'warn' : 'ok'}" aria-hidden="true"></span>
      <span>{current ? current.label : '로그 없음'}</span>
      {#if current?.lines}<span class="part">꼬리 {all.length}줄 중 오류 <b class="m" class:wn={errN > 0}>{errN}</b> · 경고 <b class="m">{warnN}</b></span>{/if}
      {#if current?.modified_at}<span class="part">마지막 수정 <b class="m">{kstStamp(current.modified_at, now.ms)}</b> · {ago(current.modified_at, now.ms)}</span>{/if}
    </p>
    {/if}

    <div class="ctl">
      <div class="procs" role="group" aria-label="프로세스">
        {#each d.logs as l (l.id)}
          <button type="button" aria-pressed={current?.id === l.id} onclick={() => (selected = l.id)}><span class="dot {l.status === 'OK' ? 'ok' : ''}" aria-hidden="true"></span>{l.label}</button>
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
          {#if !phone}<label><input type="checkbox" bind:checked={highlight} /> 오류 강조</label>{/if}
          <label><input type="checkbox" bind:checked={errorsOnly} /> 오류만</label>
          {#if !phone}<label><input type="checkbox" bind:checked={follow} /> 자동 스크롤</label>{/if}
        </div>
      {/if}
    </div>

    {#if current}
      {#if current.lines === null}
        <p class="blank"><Term domain="status" code={current.status} /> — {current.blank_reason ?? '로그를 읽지 못함'}</p>
      {:else if phone}
        <!-- 폰: 최근 줄부터, 날짜 머리 + 한 줄 한 행(시각 · 오류/경고 | 내용 두 줄까지), 누르면 원문 시트. -->
        {@const newest = [...lines].reverse()}
        {@const pmore = moreLabel(newest.length, plimit, PFIRST, '줄')}
        <div class="plog" role="log" aria-label="{current.label} 로그 — 최근 줄부터">
          {#each groupRunsBy(newest.slice(0, plimit), dayKey) as day (day.key + day.items[0].no)}
            {#if day.key}<PhoneHead level="group" title={dayHead(day.key, kstDay(now.minute))} />{/if}
            {#each day.items as l (l.no)}
              {@const t = timeOf(l)}
              <button type="button" class="lrow press" class:err={l.err} onclick={() => openRaw(l)}>
                <span class="lmeta">
                  {#if t}<span class="tnum">{t}</span>{/if}
                  {#if l.err}<b class="lv">오류</b>{:else if l.warn}<b class="lv wn">경고</b>{/if}
                </span>
                <span class="lmsg">{l.msg}</span>
              </button>
            {/each}
          {/each}
          {#if lines.length === 0}<p class="blank">일치 0{query ? ` · 찾기 "${query}"` : ''}</p>{/if}
        </div>
        {#if pmore}<PhoneMore text={pmore} onclick={() => (plimit = nextShown(newest.length, plimit, PFIRST, PSTEP))} />{/if}
        <p class="pfoot">꼬리 {all.length}줄 중 {lines.length}줄 · 서버가 최근 {d.line_cap}줄까지 읽음 · {d.masking}</p>
      {:else}
        <!-- 스크롤되는 로그 영역은 키보드로도 굴릴 수 있어야 한다(포커스 가능). -->
        <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
        <div class="tail" bind:this={box} tabindex="0" role="log" aria-label="{current.label} 로그">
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

{#if phone && rawLine}
  {@const l = rawLine}
  <Sheet open={rawOpen} onclose={() => (rawOpen = false)} label="로그 줄 원문" head={rawHead}>
    <div class="raw-b">
      {#if l.at || l.wall}<p class="raw-t tnum">{l.at ? kstStamp(l.at, now.ms) : l.wall}{l.err ? ' · 오류 모양' : l.warn ? ' · 경고 모양' : ''}</p>{/if}
      <pre class="raw">{l.text}</pre>
    </div>
  </Sheet>
{/if}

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
    .ctl {
      gap: 8px;
    }
    .procs button {
      height: 44px;
      font-size: 14px;
    }
    .find {
      flex: 1 1 100%;
      height: 44px;
    }
    .find input {
      flex: 1 1 auto;
      width: auto;
      min-width: 0;
      font-size: 16px;
    }
    .quick {
      flex-wrap: wrap;
      gap: 8px;
    }
    .qc {
      height: 44px;
      padding: 0 14px;
      font-size: 14px;
    }
    .toggles {
      flex-wrap: wrap;
      gap: 4px 16px;
      margin-left: 0;
      font-size: 14px;
    }
    .toggles label {
      min-height: 44px;
    }
    .toggles input {
      width: 20px;
      height: 20px;
      accent-color: var(--ink);
    }
    /* 폰 줄(10-27 폰 문법): 굴러가는 상자 없이 페이지 한 스크롤, 한 줄 한 행 — 위 시각 · 오류/경고(작게), 아래 내용 두 줄까지. */
    .plog {
      border-top: 1px solid var(--line);
    }
    .lrow {
      display: grid;
      gap: 2px;
      width: 100%;
      min-height: 56px;
      padding: 8px 0;
      border: 0;
      border-bottom: 1px solid var(--line);
      background: none;
      color: var(--ink);
      text-align: left;
      font: inherit;
      cursor: pointer;
    }
    .lmeta {
      display: flex;
      align-items: baseline;
      gap: 8px;
      font-size: 12px;
      color: var(--ink3);
    }
    .lv {
      font-weight: 600;
      color: var(--up);
    }
    .lv.wn {
      color: var(--warn);
    }
    .lmsg {
      display: -webkit-box;
      overflow: hidden;
      -webkit-box-orient: vertical;
      -webkit-line-clamp: 2;
      line-clamp: 2;
      font-size: 14px;
      line-height: 1.45;
      overflow-wrap: anywhere;
    }
    .pfoot {
      margin: 0;
      padding: 8px 0 0;
      font-size: 13px;
      color: var(--ink3);
    }
    .raw-h {
      margin: 0;
      padding: 0 4px 4px;
      font-size: 18px;
      font-weight: 600;
    }
    .raw-b {
      display: grid;
      gap: 8px;
      padding: 0 16px 24px;
    }
    .raw-t {
      margin: 0;
      font-size: 13px;
      color: var(--ink2);
    }
    .raw {
      margin: 0;
      padding: 12px;
      border-radius: 8px;
      background: var(--s2);
      font: 12.5px/1.6 var(--f-mono);
      white-space: pre-wrap;
      overflow-wrap: anywhere;
    }
  }
</style>
