"use strict";
(function(){
  document.documentElement.setAttribute('data-theme','light');

  var REG=[
    ['Briefing','/api/desk/briefing'],['Auto KR','/api/auto?market=KR'],['Auto US','/api/auto?market=US'],
    ['Portfolio','/api/portfolio'],['US Scan','/api/us/scan'],['US Screen','/api/us/screen'],
    ['US Shadow','/api/us/shadow_perf'],['EOD Review','/api/eod_review'],['Weekly Review','/api/weekly_review'],
    ['Completeness','/api/data_completeness'],['Holding Events','/api/holding_events'],['Ops','/api/ops'],
    ['Knowledge','/api/knowledge'],['Strategy Proposals','/api/strategy_proposals'],['Report Library','/api/reports/library']
  ];

  function stateOf(d){
    var s=d&&(d.data_status||d.status);
    if(s&&typeof s==='object') s=s.status;
    if(typeof s==='string') return s.toUpperCase();
    if(d&&d.available===false) return 'EMPTY';
    if(d&&d.ok===false) return 'ERROR';
    return 'LIVE';
  }
  function stateClass(s){
    s=String(s||'').toUpperCase();
    if(/ERROR|BROKEN|FAIL|DEGRADED|UNSUPPORTED/.test(s)) return 'err';
    if(/STALE|EMPTY|MISSING|PARTIAL|PENDING|UNAVAILABLE/.test(s)) return 'warn';
    return 'ok';
  }
  function viewLabel(){
    var key=(typeof SCREEN_OF!=='undefined'&&SCREEN_OF[curView])||curView;
    return (typeof SUB_LABEL!=='undefined'&&SUB_LABEL[curView])||(typeof NAV_LABEL!=='undefined'&&NAV_LABEL[key])||curView||'—';
  }
  function marketLabel(){
    try{
      var key=viewMarketKey(curView);
      return MARKET_VIEWS[key]?viewMarket(key):'—';
    }catch(e){return '—';}
  }
  function refreshRibbon(){
    var el=document.getElementById('v108Ribbon'); if(!el) return;
    var at=(SNAP&&(SNAP.generated_at_utc||SNAP.source_as_of))||'—';
    var scope=(typeof _surfaceScope!=='undefined'&&_surfaceScope)||'—';
    el.innerHTML='<b>V108 LIVE</b><span>'+esc(viewLabel())+' · '+esc(marketLabel())+'</span>'+
      '<span>surface '+esc(scope)+'</span><span>as-of '+esc(at)+'</span>'+
      '<span style="margin-left:auto">same FastAPI · same ledgers · /desk untouched</span>';
  }

  async function probeOne(row){
    var t=performance.now(), state='ERROR', detail='';
    try{
      var r=await fetch(row[1],{headers:{accept:'application/json'},cache:'no-store'});
      if(!r.ok) throw new Error('HTTP '+r.status);
      var d=await r.json(); state=stateOf(d);
      if(row[1].indexOf('/api/auto?market=US')===0){
        var st=d.status||{};
        detail=(st.order_capability||'')+(st.toggle_supported===false?' · toggle unsupported':'');
      } else if(d.blank_reason) detail=String(d.blank_reason).slice(0,80);
      else if(d.generated_at_utc) detail=String(d.generated_at_utc);
    }catch(e){state='ERROR';detail=String(e);}
    return {label:row[0],path:row[1],state:state,detail:detail,ms:Math.round(performance.now()-t)};
  }
  async function openInspector(){
    var box=document.getElementById('v108Inspector'), list=document.getElementById('v108Endpoints');
    if(!box||!list) return;
    box.hidden=false;
    document.getElementById('v108InspectorMeta').innerHTML=
      'view <b>'+esc(viewLabel())+'</b> · market <b>'+esc(marketLabel())+'</b><br>'+
      'surface '+esc((typeof _surfaceScope!=='undefined'&&_surfaceScope)||'—')+
      ' · snapshot '+esc((SNAP&&(SNAP.generated_at_utc||SNAP.source_as_of))||'—');
    list.innerHTML=REG.map(function(r){return '<div class="v108-endpoint"><div><b>'+esc(r[0])+
      '</b><code>'+esc(r[1])+'</code></div><span class="warn">CHECK</span></div>';}).join('');
    var results=await Promise.all(REG.map(probeOne));
    list.innerHTML=results.map(function(r){return '<div class="v108-endpoint"><div><b>'+esc(r.label)+
      '</b><code>'+esc(r.path)+'</code><code>'+esc(r.detail||'')+'</code></div><span class="'+stateClass(r.state)+'">'+
      esc(r.state)+' · '+r.ms+'ms</span></div>';}).join('');
  }
  function closeInspector(){var box=document.getElementById('v108Inspector');if(box)box.hidden=true;}

  function comparePaint(table, selected, host){
    if(!host) return;
    var rows=Array.from(selected).filter(function(r){return r&&r.isConnected;});
    if(rows.length<2){host.innerHTML='';host.hidden=true;return;}
    var headers=Array.from(table.querySelectorAll('thead th')).map(function(x){return x.textContent.trim().replace(/\s+/g,' ');});
    host.hidden=false;
    host.innerHTML='<div class="v108-compare-grid">'+rows.map(function(tr){
      var cells=Array.from(tr.children).map(function(x){return x.textContent.trim().replace(/\s+/g,' ');});
      var pairs=[];
      for(var i=0;i<Math.min(headers.length,cells.length);i++){
        if(!cells[i]||!headers[i]) continue;
        pairs.push(headers[i]+' '+cells[i]);
        if(pairs.length>=7) break;
      }
      return '<div class="v108-compare-col"><b>'+esc(cells[1]||cells[0]||'후보')+'</b><p>'+esc(pairs.join(' · '))+'</p></div>';
    }).join('')+'</div>';
  }
  function enhanceScan(){
    if(curView!=='scan') return;
    var root=document.getElementById('v-scan'), table=root&&root.querySelector('table.dense');
    if(!table||table.dataset.v108Enhanced==='1') return;
    table.dataset.v108Enhanced='1';
    var wrap=table.closest('.tbl-wrap')||table.parentElement, selected=new Set();
    var tools=document.createElement('div');tools.className='v108-scan-tools';
    tools.innerHTML='<input type="search" placeholder="현재 후보에서 종목·전략·태그 검색">'+
      '<button type="button" data-v108-clear>초기화</button><button type="button" data-v108-compare>선택 비교</button>'+
      '<span data-v108-count></span>';
    wrap.parentNode.insertBefore(tools,wrap);
    var cmp=document.createElement('div');cmp.className='v108-compare';cmp.hidden=true;wrap.parentNode.insertBefore(cmp,wrap.nextSibling);
    var body=table.tBodies[0], trs=body?Array.from(body.rows):[];
    trs.forEach(function(tr){
      var td=tr.cells[0]||tr.insertCell(0), pick=document.createElement('input');
      pick.type='checkbox';pick.className='v108-row-pick';pick.title='비교 선택';
      pick.addEventListener('click',function(e){e.stopPropagation();});
      pick.addEventListener('change',function(){
        if(pick.checked){
          if(selected.size>=3){pick.checked=false;toast('비교는 최대 3종목');return;}
          selected.add(tr);
        }else selected.delete(tr);
        tools.querySelector('[data-v108-compare]').textContent='선택 비교 '+selected.size+'/3';
        comparePaint(table,selected,cmp);
      });
      td.appendChild(pick);
    });
    function filter(){
      var q=tools.querySelector('input').value.trim().toLowerCase(), shown=0;
      trs.forEach(function(tr){var on=!q||tr.innerText.toLowerCase().indexOf(q)>=0;tr.style.display=on?'':'none';if(on)shown++;});
      tools.querySelector('[data-v108-count]').textContent='표시 '+shown+' / '+trs.length;
    }
    tools.querySelector('input').addEventListener('input',filter);
    tools.querySelector('[data-v108-clear]').addEventListener('click',function(){tools.querySelector('input').value='';filter();});
    tools.querySelector('[data-v108-compare]').addEventListener('click',function(){comparePaint(table,selected,cmp);});
    filter();
  }

  var originalScan=(typeof renderScan==='function')?renderScan:null;
  if(originalScan){
    renderScan=function(s){originalScan(s);setTimeout(enhanceScan,0);};
    if(typeof RENDER_FNS!=='undefined') RENDER_FNS.scan=renderScan;
  }

  var open=document.getElementById('v108InspectorBtn'), close=document.getElementById('v108InspectorClose');
  if(open) open.addEventListener('click',openInspector);
  if(close) close.addEventListener('click',closeInspector);
  document.addEventListener('keydown',function(e){if(e.key==='Escape') closeInspector();});
  window.addEventListener('hashchange',function(){setTimeout(refreshRibbon,0);});
  setInterval(refreshRibbon,1500);
  setTimeout(function(){refreshRibbon();if(curView==='scan')enhanceScan();},300);
})();