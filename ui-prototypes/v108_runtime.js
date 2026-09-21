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
/* ── V108 mobile analysis + relationship map ─────────────────────────────── */
var _v108MapCache=null,_v108MapPromise=null;
function v108LoadMap(){
  if(_v108MapCache) return Promise.resolve(_v108MapCache);
  if(_v108MapPromise) return _v108MapPromise;
  _v108MapPromise=fetch('/api/v2/map',{headers:{accept:'application/json'}}).then(function(r){
    if(!r.ok) throw new Error('HTTP '+r.status); return r.json();
  }).then(function(d){_v108MapCache=d;return d;}).finally(function(){_v108MapPromise=null;});
  return _v108MapPromise;
}
function v108RelationCard(code){
  var host=document.getElementById('v108RelationCard');
  if(!host) return;
  host.innerHTML='<div class="v108-rel-loading">관계지도 불러오는 중…</div>';
  v108LoadMap().then(function(map){
    var nodes=(map&&map.nodes)||[], me=null;
    for(var i=0;i<nodes.length;i++) if(String(nodes[i].symbol)===String(code)){me=nodes[i];break;}
    if(!me){host.innerHTML='<div class="note">시장지도에 이 종목의 섹터 멤버십이 없습니다.</div>';return;}
    var peers=nodes.filter(function(n){return n.sector_id===me.sector_id&&n.symbol!==me.symbol;})
      .sort(function(a,b){return Number(b.mcap_100m||0)-Number(a.mcap_100m||0);}).slice(0,8);
    var radar=((((SNAP||{}).stock_ownership_radar)||{}).rows)||[];
    var own=radar.find(function(r){return String(r.symbol)===String(code);});
    var linked=((((SNAP||{}).linked_ideas)||{}).rows)||[];
    var ideaCount=linked.filter(function(r){return String(r.symbol||r.source_symbol||'')===String(code);}).length;
    host.innerHTML='<div class="v108-rel-head"><div><b>'+esc(me.name||me.symbol)+'</b><small>'+
      esc(me.market+' · '+me.sector_id)+'</small></div><span>'+fmtNum(peers.length)+' peers</span></div>'+
      '<div class="v108-rel-flow"><div class="v108-rel-center" onclick="openAnalysis(\''+inlineToken(me.symbol)+'\')">'+
      '<span>'+esc(me.name||me.symbol)+'</span><small>'+esc(me.symbol)+'</small></div>'+
      '<div class="v108-rel-lines">'+peers.map(function(p){
        return '<button type="button" class="v108-rel-peer" onclick="openMarketSymbol(\''+inlineToken(p.symbol)+'\',\''+esc(p.analysis_market||p.market||'KR')+'\')">'+
          '<span>'+esc(p.name||p.symbol)+'</span><small>'+esc(p.symbol)+' · '+(p.mcap_100m?fmtNum(p.mcap_100m)+'억':'시총 미수집')+'</small></button>';
      }).join('')+'</div></div>'+
      '<div class="v108-rel-meta"><span>섹터 멤버십 · /api/v2/map</span>'+
      '<span>소유구조 '+(own?'OBSERVED':'—')+'</span><span>linked ideas '+ideaCount+'</span></div>'+
      '<p class="note">현재 1차 관계선은 실제 섹터 멤버십 기준입니다. 소유구조·공시·뉴스·ETF 보유 관계는 근거가 있는 축부터 단계적으로 추가하며, 비어 있는 linked_ideas는 관계를 지어내지 않습니다.</p>';
  }).catch(function(e){host.innerHTML='<div class="note" style="color:var(--err)">관계지도 조회 실패 · '+esc(String(e))+'</div>';});
}
function v108EnhanceAnalysis(){
  if(curView!=='analysis'||!_curAnalysisCode) return;
  var root=document.getElementById('v-analysis'); if(!root||root.dataset.v108Analysis==='1') return;
  root.dataset.v108Analysis='1';
  var atlas=root.querySelector('.atlas-surface')||root;
  var rel=document.createElement('section');
  rel.className='v108-rel-card';rel.id='v108RelationCard';
  rel.innerHTML='<div class="v108-rel-loading">관계지도 준비 중…</div>';
  atlas.appendChild(rel);
  v108RelationCard(_curAnalysisCode);
}
var _v108AnalysisObserver=new MutationObserver(function(){if(curView==='analysis')setTimeout(v108EnhanceAnalysis,0);});
var _v108AnalysisRoot=document.getElementById('v-analysis');
if(_v108AnalysisRoot)_v108AnalysisObserver.observe(_v108AnalysisRoot,{childList:true,subtree:false});

var _v108RelSurface=null,_v108RelPromise=null;
function v108LoadRelSurface(){
  if(_v108RelSurface) return Promise.resolve(_v108RelSurface);
  if(_v108RelPromise) return _v108RelPromise;
  _v108RelPromise=fetch('/api/desk/surface?sections=stock_ownership_radar,linked_ideas',{headers:{accept:'application/json'}})
    .then(function(r){if(!r.ok)throw new Error('HTTP '+r.status);return r.json();})
    .then(function(d){_v108RelSurface=d;return d;}).finally(function(){_v108RelPromise=null;});
  return _v108RelPromise;
}
function v108SharedOwners(code, radar){
  var rows=(radar&&radar.rows)||[], me=rows.find(function(r){return String(r.symbol)===String(code);});
  if(!me) return [];
  var reporters={};
  (me.underlying_events||[]).forEach(function(e){var r=String(e.reporter||'').trim();if(r)reporters[r]=1;});
  if(!Object.keys(reporters).length) return [];
  var out=[];
  rows.forEach(function(r){
    if(String(r.symbol)===String(code))return;
    var shared={};
    (r.underlying_events||[]).forEach(function(e){var x=String(e.reporter||'').trim();if(x&&reporters[x])shared[x]=1;});
    var names=Object.keys(shared);
    if(names.length) out.push({symbol:r.symbol,name:r.name||r.symbol,market:r.market||'KR',shared:names});
  });
  return out.sort(function(a,b){return b.shared.length-a.shared.length;}).slice(0,4);
}
function v108RelationCard(code){
  var host=document.getElementById('v108RelationCard');if(!host)return;
  host.innerHTML='<div class="v108-rel-loading">관계지도 불러오는 중…</div>';
  Promise.all([v108LoadMap(),v108LoadRelSurface()]).then(function(rs){
    var map=rs[0]||{},rel=rs[1]||{},nodes=map.nodes||[],me=null;
    for(var i=0;i<nodes.length;i++)if(String(nodes[i].symbol)===String(code)){me=nodes[i];break;}
    if(!me){host.innerHTML='<div class="note">시장지도에 이 종목의 섹터 멤버십이 없습니다.</div>';return;}
    var peers=nodes.filter(function(n){return n.sector_id===me.sector_id&&n.symbol!==me.symbol;})
      .sort(function(a,b){return Number(b.mcap_100m||0)-Number(a.mcap_100m||0);}).slice(0,8);
    var shared=v108SharedOwners(code,rel.stock_ownership_radar||{});
    var linked=((rel.linked_ideas||{}).rows)||[];
    var ideaRows=linked.filter(function(r){return String(r.symbol||r.source_symbol||'')===String(code);});
    function peerButton(p,reason){
      return '<button type="button" class="v108-rel-peer" onclick="openMarketSymbol(\''+inlineToken(p.symbol)+'\',\''+esc(p.analysis_market||p.market||'KR')+'\')"><span>'+
        esc(p.name||p.symbol)+'</span><small>'+esc(reason)+'</small></button>';
    }
    var sectorHtml=peers.map(function(p){return peerButton(p,'같은 섹터 · '+p.symbol+(p.mcap_100m?' · '+fmtNum(p.mcap_100m)+'억':''));}).join('');
    var ownerHtml=shared.length?shared.map(function(p){return peerButton(p,'공통 보고자 · '+p.shared.slice(0,2).join(' / '));}).join(''):
      '<div class="v108-rel-empty">공통 주요주주/보고자 연결 없음</div>';
    host.innerHTML='<div class="v108-rel-head"><div><b>관계지도 · '+esc(me.name||me.symbol)+'</b><small>'+esc(me.market+' · '+me.sector_id)+'</small></div><span>실제 근거만</span></div>'+
      '<div class="v108-rel-flow"><div class="v108-rel-center"><span>'+esc(me.name||me.symbol)+'</span><small>'+esc(me.symbol)+'</small></div>'+
      '<div><div class="v108-rel-group"><b>같은 섹터</b><small>/api/v2/map</small></div><div class="v108-rel-lines">'+sectorHtml+'</div></div></div>'+
      '<div class="v108-rel-secondary"><div class="v108-rel-group"><b>소유·공시 연결</b><small>공통 reporter 기준</small></div><div class="v108-rel-lines">'+ownerHtml+'</div></div>'+
      '<div class="v108-rel-meta"><span>섹터 peers '+peers.length+'</span><span>ownership links '+shared.length+'</span><span>linked ideas '+ideaRows.length+'</span></div>'+
      '<p class="note">관계선은 실제 섹터 멤버십 또는 공통 주요주주/공시 보고자 근거만 사용합니다. linked_ideas가 비어 있으면 아이디어 관계를 만들지 않습니다.</p>';
  }).catch(function(e){host.innerHTML='<div class="note" style="color:var(--err)">관계지도 조회 실패 · '+esc(String(e))+'</div>';});
}
function v108DeepLink(){
  try{
    var q=new URLSearchParams(location.search),sym=String(q.get('symbol')||'').trim().toUpperCase();
    if(!sym)return;
    var market=String(q.get('market')||'KR').toUpperCase();
    var tries=0,t=setInterval(function(){
      tries++;
      if(typeof SNAP!=='undefined'&&SNAP&&typeof openAnalysis==='function'){
        clearInterval(t);_mkts[sym]=market;openAnalysis(sym,true);
      }else if(tries>140)clearInterval(t);
    },300);
  }catch(e){}
}
setTimeout(v108DeepLink,100);

(function v108RelationFocus(){
  try{
    var q=new URLSearchParams(location.search);if(q.get('focus')!=='relations')return;
    var tries=0,t=setInterval(function(){
      tries++;var h=document.getElementById('v108RelationCard');
      if(h&&h.innerText&&h.innerText.indexOf('관계지도')>=0){clearInterval(t);h.scrollIntoView({block:'start'});}
      else if(tries>40)clearInterval(t);
    },300);
  }catch(e){}
})();
(function v108AuditMode(){
  var q;try{q=new URLSearchParams(location.search);}catch(e){return;}
  if(q.get('audit')!=='1')return;
  var sym=String(q.get('symbol')||'').trim().toUpperCase();
  var focus=String(q.get('focus')||'');
  var expected=String((location.hash||'#brief').replace(/^#/,'').split('/')[0]||'brief');
  function rect(el){if(!el)return null;var r=el.getBoundingClientRect();return{x:r.x,y:r.y,w:r.width,h:r.height,right:r.right,bottom:r.bottom};}
  function offenders(root){
    if(!root)return[];
    return Array.from(root.querySelectorAll('*')).filter(function(el){
      var r=el.getBoundingClientRect();if(r.width<=0||r.height<=0)return false;
      if(r.right<=innerWidth+1&&r.left>=-1)return false;
      var p=el;
      while(p&&p!==root){
        var cs=getComputedStyle(p);
        if(cs.overflowX==='auto'||cs.overflowX==='scroll')return false;
        p=p.parentElement;
      }
      return true;
    }).slice(0,16).map(function(el){var r=el.getBoundingClientRect();return{tag:el.tagName,cls:String(el.className||'').slice(0,90),left:Math.round(r.left),right:Math.round(r.right),width:Math.round(r.width)};});
  }
  var tries=0,t=setInterval(function(){
    tries++;if(typeof SNAP==='undefined'||!SNAP)return;
    if(sym&&curView!=='analysis')return;
    if(!sym&&expected&&curView!==expected)return;
    var rel=document.getElementById('v108RelationCard')||document.getElementById('v108RelationTabHost');
    if(focus==='relations'&&(!rel||rel.innerText.indexOf('관계지도')<0))return;
    clearInterval(t);
    var active=document.querySelector('.view.active'),main=document.querySelector('.main'),rail=document.querySelector('.rail');
    var report={
      viewport:{w:innerWidth,h:innerHeight},curView:curView,expected:expected,
      document:{sw:document.documentElement.scrollWidth,cw:document.documentElement.clientWidth},
      main:main?{sw:main.scrollWidth,cw:main.clientWidth,sh:main.scrollHeight,ch:main.clientHeight}:null,
      active:active?active.id:null,activeRect:rect(active),railRect:rect(rail),
      chart:rect(document.querySelector('#tvChart')||document.querySelector('#cvChart')),
      tabs:rect(document.querySelector('#anlTabBody')&&document.querySelector('#anlTabBody').previousElementSibling),
      relation:rect(rel),relationText:(rel?rel.innerText:'').slice(0,350),
      scanTools:rect(document.querySelector('.v108-scan-tools')),
      offenders:offenders(active)
    };
    var pre=document.createElement('pre');pre.id='v108AuditReport';pre.style.display='none';pre.textContent=JSON.stringify(report);document.body.appendChild(pre);
    document.body.setAttribute('data-v108-audit','ready');
  },300);
  setTimeout(function(){if(tries>150&&t)clearInterval(t);},48000);
})();
/* ── V108 relation tab: one canonical relation surface in instrument analysis ── */
function v108RenderRelations(host,code){
  if(!host)return;
  host.innerHTML='<div class="v108-rel-loading">관계지도 불러오는 중…</div>';
  Promise.all([v108LoadMap(),v108LoadRelSurface()]).then(function(rs){
    var map=rs[0]||{},rel=rs[1]||{},nodes=map.nodes||[],me=null;
    for(var i=0;i<nodes.length;i++)if(String(nodes[i].symbol)===String(code)){me=nodes[i];break;}
    if(!me){host.innerHTML='<div class="note">시장지도에 이 종목의 섹터 멤버십이 없습니다.</div>';return;}
    var peers=nodes.filter(function(n){return n.sector_id===me.sector_id&&n.symbol!==me.symbol;})
      .sort(function(a,b){return Number(b.mcap_100m||0)-Number(a.mcap_100m||0);}).slice(0,8);
    var shared=v108SharedOwners(code,rel.stock_ownership_radar||{});
    var linked=((rel.linked_ideas||{}).rows)||[];
    var ideaRows=linked.filter(function(r){return String(r.symbol||r.source_symbol||'')===String(code);});
    function peerButton(p,reason){
      return '<button type="button" class="v108-rel-peer" onclick="openMarketSymbol(\''+inlineToken(p.symbol)+'\',\''+
        esc(p.analysis_market||p.market||'KR')+'\')"><span>'+esc(p.name||p.symbol)+'</span><small>'+esc(reason)+'</small></button>';
    }
    var sectorHtml=peers.map(function(p){
      return peerButton(p,'같은 섹터 · '+p.symbol+(p.mcap_100m?' · '+fmtNum(p.mcap_100m)+'억':''));
    }).join('');
    var ownerHtml=shared.length?shared.map(function(p){
      return peerButton(p,'공통 보고자 · '+p.shared.slice(0,2).join(' / '));
    }).join(''):'<div class="v108-rel-empty">공통 주요주주/보고자 연결 없음</div>';
    host.innerHTML=
      '<div class="v108-rel-head"><div><b>관계지도 · '+esc(me.name||me.symbol)+'</b><small>'+
      esc(me.market+' · '+me.sector_id)+'</small></div><span>실제 근거만</span></div>'+
      '<div class="v108-rel-flow"><div class="v108-rel-center"><span>'+esc(me.name||me.symbol)+'</span><small>'+
      esc(me.symbol)+'</small></div><div><div class="v108-rel-group"><b>같은 섹터</b><small>/api/v2/map</small></div>'+
      '<div class="v108-rel-lines">'+sectorHtml+'</div></div></div>'+
      '<div class="v108-rel-secondary"><div class="v108-rel-group"><b>소유·공시 연결</b><small>공통 reporter 기준</small></div>'+
      '<div class="v108-rel-lines">'+ownerHtml+'</div></div>'+
      '<div class="v108-rel-meta"><span>섹터 peers '+peers.length+'</span><span>ownership links '+shared.length+
      '</span><span>linked ideas '+ideaRows.length+'</span></div>'+
      '<p class="note">관계선은 실제 섹터 멤버십 또는 공통 주요주주/공시 보고자 근거만 사용합니다. '+
      'linked_ideas가 비어 있으면 아이디어 관계를 만들지 않습니다.</p>';
  }).catch(function(e){host.innerHTML='<div class="note" style="color:var(--err)">관계지도 조회 실패 · '+esc(String(e))+'</div>';});
}
function v108RelationCard(code){v108RenderRelations(document.getElementById('v108RelationCard'),code);}
function v108EnhanceAnalysis(){ /* relation is rendered by the analysis tab; no duplicate bottom panel */ }
if(typeof ANL_TABS!=='undefined'&&Array.isArray(ANL_TABS)&&!ANL_TABS.some(function(t){return t[0]==='rel';})){
  var _v108SumIndex=ANL_TABS.findIndex(function(t){return t[0]==='sum';});
  ANL_TABS.splice(_v108SumIndex>=0?_v108SumIndex+1:ANL_TABS.length,0,['rel','관계']);
}
var _v108BaseAnlTab=anlTab;
anlTab=function(k,btn){
  if(k!=='rel')return _v108BaseAnlTab(k,btn);
  _anlTab='rel';
  var el=$('anlTabBody');if(!el||!_curAnalysisCode)return;
  activateTabButton('analysis','rel','anlTabBody',btn);
  el.innerHTML='<div id="v108RelationTabHost" class="v108-rel-card"></div>';
  v108RenderRelations($('v108RelationTabHost'),_curAnalysisCode);
};
window.anlTab=anlTab;
function v108DeepLink(){
  try{
    var q=new URLSearchParams(location.search),sym=String(q.get('symbol')||'').trim().toUpperCase();
    if(!sym)return;
    var market=String(q.get('market')||'KR').toUpperCase(),focus=String(q.get('focus')||'');
    var tries=0,t=setInterval(function(){
      tries++;
      if(typeof SNAP!=='undefined'&&SNAP&&typeof openAnalysis==='function'){
        clearInterval(t);_mkts[sym]=market;if(focus==='relations')_anlTab='rel';openAnalysis(sym,true);
      }else if(tries>140)clearInterval(t);
    },300);
  }catch(e){}
}

/* ── V108 relationship truth fix: US exchange group is not a sector ── */
var _v108UsScreenCache=null,_v108UsScreenPromise=null;
function v108LoadUsScreen(){
  if(_v108UsScreenCache)return Promise.resolve(_v108UsScreenCache);
  if(_v108UsScreenPromise)return _v108UsScreenPromise;
  _v108UsScreenPromise=fetch('/api/us/screen',{headers:{accept:'application/json'}})
    .then(function(r){if(!r.ok)throw new Error('HTTP '+r.status);return r.json();})
    .then(function(d){_v108UsScreenCache=d;return d;}).finally(function(){_v108UsScreenPromise=null;});
  return _v108UsScreenPromise;
}
function v108UsdCap(v){
  v=Number(v);if(!isFinite(v)||v<=0)return'시총 미수집';
  if(v>=1e12)return'$'+(v/1e12).toFixed(2)+'T';
  if(v>=1e9)return'$'+(v/1e9).toFixed(1)+'B';
  if(v>=1e6)return'$'+(v/1e6).toFixed(0)+'M';
  return'$'+fmtNum(v);
}
function v108SectorContext(code,map,usScreen){
  var nodes=(map&&map.nodes)||[],me=null;
  for(var i=0;i<nodes.length;i++)if(String(nodes[i].symbol)===String(code)){me=nodes[i];break;}
  if(!me)return{me:null,peers:[],label:'섹터 미확인',source:'none'};
  if(me.sector_quality==='HEALTHY'){
    var sec=((map&&map.sectors)||[]).find(function(s){return s.id===me.sector_id;});
    var peers=nodes.filter(function(n){return n.sector_id===me.sector_id&&n.symbol!==me.symbol&&n.sector_quality==='HEALTHY';})
      .sort(function(a,b){return Number(b.mcap_100m||0)-Number(a.mcap_100m||0);}).slice(0,8);
    return{me:me,peers:peers,label:(sec&&sec.name)||me.sector_id,source:'/api/v2/map',kind:'KR_MAP'};
  }
  if(me.analysis_market==='US'){
    var rows=(usScreen&&usScreen.rows)||[],row=rows.find(function(r){return String(r.symbol)===String(code);});
    var sector=row&&String(row.sector||'').trim();
    if(sector){
      var peers=rows.filter(function(r){return r.symbol!==code&&String(r.sector||'').trim()===sector;})
        .sort(function(a,b){return Number(b.market_cap_usd||0)-Number(a.market_cap_usd||0);}).slice(0,8)
        .map(function(r){return{symbol:r.symbol,name:r.name||r.symbol,market:'US',analysis_market:'US',
          market_cap_usd:r.market_cap_usd,composite_score:r.composite_score};});
      return{me:me,peers:peers,label:sector,source:'/api/us/screen',kind:'US_SCREEN'};
    }
  }
  return{me:me,peers:[],label:'섹터 미수집',source:'none',kind:'MISSING'};
}
function v108RenderRelations(host,code){
  if(!host)return;
  host.innerHTML='<div class="v108-rel-loading">관계지도 불러오는 중…</div>';
  Promise.all([v108LoadMap(),v108LoadRelSurface(),v108LoadUsScreen()]).then(function(rs){
    var map=rs[0]||{},rel=rs[1]||{},usScreen=rs[2]||{},ctx=v108SectorContext(code,map,usScreen),me=ctx.me;
    if(!me){host.innerHTML='<div class="note">시장지도에 이 종목이 없습니다.</div>';return;}
    var shared=v108SharedOwners(code,rel.stock_ownership_radar||{});
    var linked=((rel.linked_ideas||{}).rows)||[];
    var ideaRows=linked.filter(function(r){return String(r.symbol||r.source_symbol||'')===String(code);});
    function peerButton(p,reason){
      return '<button type="button" class="v108-rel-peer" onclick="openMarketSymbol(\''+inlineToken(p.symbol)+'\',\''+
        esc(p.analysis_market||p.market||'KR')+'\')"><span>'+esc(p.name||p.symbol)+'</span><small>'+esc(reason)+'</small></button>';
    }
    var sectorHtml=ctx.peers.length?ctx.peers.map(function(p){
      var tail=ctx.kind==='US_SCREEN'?(v108UsdCap(p.market_cap_usd)+' · score '+fmtScore(p.composite_score)):
        (p.mcap_100m?fmtNum(p.mcap_100m)+'억':'시총 미수집');
      return peerButton(p,ctx.label+' · '+tail);
    }).join(''):'<div class="v108-rel-empty">검증된 섹터 peer 없음</div>';
    var ownerHtml=shared.length?shared.map(function(p){
      return peerButton(p,'공통 공시 보고자 · '+p.shared.slice(0,2).join(' / '));
    }).join(''):'<div class="v108-rel-empty">공통 주요주주/보고자 연결 없음</div>';
    host.innerHTML='<div class="v108-rel-head"><div><b>관계지도 · '+esc(me.name||me.symbol)+'</b><small>'+
      esc((me.analysis_market||me.market)+' · '+ctx.label)+'</small></div><a class="v108-map-link" href="/v2?symbol='+
      encodeURIComponent(me.symbol)+'">섹터지도 ↗</a></div>'+
      '<div class="v108-rel-flow"><div class="v108-rel-center"><span>'+esc(me.name||me.symbol)+'</span><small>'+esc(me.symbol)+'</small></div>'+
      '<div><div class="v108-rel-group"><b>같은 섹터</b><small>'+esc(ctx.source)+'</small></div><div class="v108-rel-lines">'+sectorHtml+'</div></div></div>'+
      '<div class="v108-rel-secondary"><div class="v108-rel-group"><b>소유·공시 연결</b><small>공통 reporter 기준</small></div>'+
      '<div class="v108-rel-lines">'+ownerHtml+'</div></div>'+
      '<div class="v108-rel-meta"><span>sector peers '+ctx.peers.length+'</span><span>ownership links '+shared.length+
      '</span><span>linked ideas '+ideaRows.length+'</span></div>'+
      '<p class="note">KR은 HEALTHY 섹터만 /api/v2/map으로 연결하고, US는 /api/us/screen의 실제 sector 라벨을 사용합니다. '+
      '거래소 묶음은 섹터로 취급하지 않습니다.</p>';
  }).catch(function(e){host.innerHTML='<div class="note" style="color:var(--err)">관계지도 조회 실패 · '+esc(String(e))+'</div>';});
}
function v108RelationCard(code){v108RenderRelations(document.getElementById('v108RelationCard'),code);}

(function v108MobileTools(){
  var atlas=document.getElementById('sheetAtlasBtn');if(!atlas||document.getElementById('sheetPlanBtn'))return;
  var btn=document.createElement('button');btn.type='button';btn.id='sheetPlanBtn';
  btn.innerHTML='<span class="glyph">▥</span>계획·진행률';
  btn.addEventListener('click',function(){location.href='/plan';});
  atlas.insertAdjacentElement('afterend',btn);
})();
/* ── V108 compact relation adapter — final renderer ─────────────────────── */
var _v108CompactRelations={};
function v108LoadCompactRelations(code,market){
  var key=String(market||'KR')+':'+String(code||'').toUpperCase();
  if(_v108CompactRelations[key])return Promise.resolve(_v108CompactRelations[key]);
  return fetch('/api/stock/relations?symbol='+encodeURIComponent(code)+'&market='+encodeURIComponent(market||'KR'),{
    headers:{accept:'application/json'},cache:'no-store'
  }).then(function(r){if(!r.ok)throw new Error('HTTP '+r.status);return r.json();})
    .then(function(d){_v108CompactRelations[key]=d;return d;});
}
function v108RenderRelations(host,code){
  if(!host)return;
  var market=(typeof marketOf==='function'?marketOf(code):'KR');
  host.innerHTML='<div class="v108-rel-loading">관계지도 불러오는 중…</div>';
  v108LoadCompactRelations(code,market).then(function(d){
    if(!d||d.ok===false){host.innerHTML='<div class="note">관계 데이터를 읽지 못했습니다.</div>';return;}
    var center=d.center||{symbol:code,name:code,market:market};
    var sec=d.sector||{},own=d.ownership||{},news=d.news||{},etf=d.etf||{},linked=d.linked_ideas||{};
    function peerButton(p,reason){
      return '<button type="button" class="v108-rel-peer" onclick="openMarketSymbol(\''+inlineToken(p.symbol)+'\',\''+
        esc(p.market||'KR')+'\')"><span>'+esc(p.name||p.symbol)+'</span><small>'+esc(reason)+'</small></button>';
    }
    var sectorPeers=sec.peers||[];
    var sectorHtml=sectorPeers.length?sectorPeers.map(function(p){
      var tail=p.market_cap_usd!=null?(v108UsdCap(p.market_cap_usd)+(p.composite_score!=null?' · score '+fmtScore(p.composite_score):'')):
        (p.mcap_100m!=null?fmtNum(p.mcap_100m)+'억':'시총 미수집');
      return peerButton(p,(sec.label||'같은 섹터')+' · '+tail);
    }).join(''):'<div class="v108-rel-empty">'+esc(sec.blank_reason||'검증된 섹터 peer 없음')+'</div>';
    var ownerPeers=own.peers||[];
    var ownerHtml=ownerPeers.length?ownerPeers.map(function(p){
      return peerButton(p,'공통 공시 보고자 · '+(p.shared_reporters||[]).slice(0,2).join(' / '));
    }).join(''):'<div class="v108-rel-empty">'+esc(own.blank_reason||'공통 주요주주/보고자 연결 없음')+'</div>';
    var newsPeers=news.peers||[];
    var newsHtml=newsPeers.length?newsPeers.map(function(p){
      var article=(p.articles&&p.articles[0])||{};
      var reason='동일 기사 '+Number(p.shared_count||1)+'건'+(article.title?' · '+article.title:'');
      return peerButton(p,reason);
    }).join(''):'<div class="v108-rel-empty">'+esc(news.blank_reason||'동일 기사로 연결된 종목 없음')+'</div>';
    var etfMemberships=etf.memberships||[],etfSeen={},etfPeers=[];
    etfMemberships.forEach(function(f){
      (f.peers||[]).forEach(function(p){
        var key=String(p.symbol||'').toUpperCase();if(!key)return;
        if(!etfSeen[key]){etfSeen[key]={symbol:p.symbol,name:p.name,market:p.market||'US',funds:[]};etfPeers.push(etfSeen[key]);}
        etfSeen[key].funds.push(String(f.fund_ticker||'ETF')+' '+(p.weight_pct!=null?fmtPct(p.weight_pct,{digits:2}):''));
      });
    });
    etfPeers=etfPeers.slice(0,8);
    var etfHtml=etfPeers.length?etfPeers.map(function(p){
      return peerButton(p,'동일 ETF · '+p.funds.slice(0,2).join(' / '));
    }).join(''):'<div class="v108-rel-empty">'+esc(etf.blank_reason||'ETF 동시보유 관계 없음')+'</div>';
    host.innerHTML='<div class="v108-rel-head"><div><b>관계지도 · '+esc(center.name||center.symbol)+'</b><small>'+
      esc((center.market||market)+' · '+(sec.label||'섹터 미확인'))+'</small></div><a class="v108-map-link" href="/v2?symbol='+
      encodeURIComponent(center.symbol||code)+'">섹터지도 ↗</a></div>'+
      '<div class="v108-rel-flow"><div class="v108-rel-center"><span>'+esc(center.name||center.symbol)+'</span><small>'+
      esc(center.symbol||code)+'</small></div><div><div class="v108-rel-group"><b>같은 섹터</b><small>'+
      esc(sec.source||sec.status||'MISSING')+'</small></div><div class="v108-rel-lines">'+sectorHtml+'</div></div></div>'+
      '<div class="v108-rel-secondary"><div class="v108-rel-group"><b>소유·공시 연결</b><small>'+
      esc(own.source||own.status||'MISSING')+'</small></div><div class="v108-rel-lines">'+ownerHtml+'</div></div>'+
      '<div class="v108-rel-secondary"><div class="v108-rel-group"><b>같은 기사에 함께 등장</b><small>'+
      esc(news.relation_rule||news.status||'MISSING')+' · 인과/사업관계 아님</small></div><div class="v108-rel-lines">'+newsHtml+'</div></div>'+
      '<div class="v108-rel-secondary"><div class="v108-rel-group"><b>섹터 ETF 동시보유</b><small>'+
      esc(etf.status||'MISSING')+' · OBSERVATION · weight 0</small></div><div class="v108-rel-lines">'+etfHtml+'</div></div>'+
      '<div class="v108-rel-meta"><span>sector peers '+sectorPeers.length+'</span><span>ownership links '+ownerPeers.length+
      '</span><span>news links '+newsPeers.length+'</span><span>ETF memberships '+etfMemberships.length+'</span><span>linked ideas '+Number(linked.count||0)+
      '</span><span>'+esc(d.authority||'READ_ONLY')+'</span></div>'+
      '<p class="note">관계는 서버의 stock_relations.v1 projection이 소유합니다. KR은 HEALTHY 섹터, US는 US Screen sector, '+
      '소유 연결은 동일 reporter 관측만 사용하며 거래소 묶음이나 빈 linked_ideas를 관계로 합성하지 않습니다.</p>';
  }).catch(function(e){host.innerHTML='<div class="note" style="color:var(--err)">관계지도 조회 실패 · '+esc(String(e))+'</div>';});
}
function v108RelationCard(code){v108RenderRelations(document.getElementById('v108RelationCard'),code);}
if(typeof REG!=='undefined'&&Array.isArray(REG)&&!REG.some(function(x){return x[0]==='Relations';})){
  REG.push(['Relations','/api/stock/relations?symbol=119850&market=KR']);
}

/* warm compact relations while the user is reading the chart/summary */
var _v108PrefetchRelationKey='';
setInterval(function(){
  if(typeof curView==='undefined'||curView!=='analysis'||!_curAnalysisCode)return;
  var market=typeof marketOf==='function'?marketOf(_curAnalysisCode):'KR';
  var key=market+':'+String(_curAnalysisCode).toUpperCase();
  if(key===_v108PrefetchRelationKey)return;
  _v108PrefetchRelationKey=key;
  v108LoadCompactRelations(_curAnalysisCode,market).catch(function(){
    if(_v108PrefetchRelationKey===key)_v108PrefetchRelationKey='';
  });
},700);

(function v108MapEntrypoints(){
  var atlas=document.querySelector('.titlebar a[href="/atlas"]');
  if(atlas&&!document.getElementById('v108MapTop')){
    var a=document.createElement('a');a.id='v108MapTop';a.className='theme-btn';a.href='/v2';a.textContent='섹터지도';a.title='섹터→종목 관계지도';
    atlas.insertAdjacentElement('beforebegin',a);
  }
  var sheetAtlas=document.getElementById('sheetAtlasBtn');
  if(sheetAtlas&&!document.getElementById('sheetMapBtn')){
    var b=document.createElement('button');b.type='button';b.id='sheetMapBtn';b.innerHTML='<span class="glyph">◎</span>섹터지도';
    b.addEventListener('click',function(){location.href='/v2';});
    sheetAtlas.insertAdjacentElement('beforebegin',b);
  }
})();
setTimeout(v108DeepLink,0);

/* V108 mobile chart resize after layout settles */
function v108ResizeAnalysisChart(){
  if(typeof curView==='undefined'||curView!=='analysis')return;
  var el=document.getElementById('tvChart');
  if(!el||el.clientWidth<=0||el.clientHeight<=0)return;
  try{
    if(typeof _lwcChart!=='undefined'&&_lwcChart&&typeof _lwcChart.resize==='function'){
      _lwcChart.resize(el.clientWidth,el.clientHeight,true);
    }
  }catch(e){}
}
if(typeof openAnalysis==='function'){
  var _v108OpenAnalysisBase=openAnalysis;
  openAnalysis=function(){
    var out=_v108OpenAnalysisBase.apply(this,arguments);
    setTimeout(v108ResizeAnalysisChart,0);
    setTimeout(v108ResizeAnalysisChart,120);
    setTimeout(v108ResizeAnalysisChart,480);
    return out;
  };
  window.openAnalysis=openAnalysis;
}
window.addEventListener('resize',function(){setTimeout(v108ResizeAnalysisChart,80);});

/* ── V108 shared symbol presentation: Korean display name + icon ───────── */
var _v108IdentityCache={};
function v108NameFromMap(symbol){
  var s=String(symbol||'').toUpperCase();
  if(_v108MapCache&&Array.isArray(_v108MapCache.nodes)){
    var n=_v108MapCache.nodes.find(function(x){return String(x.symbol||'').toUpperCase()===s;});
    if(n&&n.name)return String(n.name);
  }
  return '';
}
function v108Monogram(name,symbol){
  var t=String(name||'').trim();
  if(t)return t.charAt(0).toUpperCase();
  return String(symbol||'?').slice(0,2).toUpperCase();
}
function v108IconHtml(meta,cls){
  meta=meta||{};cls=cls||'';
  var name=meta.display_name||meta.name||meta.symbol||'';
  var url=meta.logo_url||meta.icon_url||meta.favicon_url||meta.favicon_fallback_url||'';
  var second=(meta.favicon_url&&meta.favicon_url!==url?meta.favicon_url:'')||
    (meta.favicon_fallback_url&&meta.favicon_fallback_url!==url?meta.favicon_fallback_url:'');
  var fallback='<span class="v108-symbol-fallback">'+esc(v108Monogram(name,meta.symbol))+'</span>';
  if(!url)return '<span class="v108-symbol-icon '+cls+'">'+fallback+'</span>';
  return '<span class="v108-symbol-icon '+cls+'">'+fallback+
    '<img src="'+esc(url)+'" data-fallback-src="'+esc(second)+'" alt="" loading="lazy" referrerpolicy="no-referrer" '+
    'onerror="if(this.dataset.fallbackSrc){this.src=this.dataset.fallbackSrc;this.dataset.fallbackSrc=\'\';}else{this.remove();}"></span>';
}
function v108SymbolHtml(meta,opts){
  meta=meta||{};opts=opts||{};
  var name=meta.display_name||meta.name||v108NameFromMap(meta.symbol)||meta.symbol||'—';
  var market=meta.exchange||meta.market_label||meta.market||'';
  var sector=meta.sector||'';
  var sub=[meta.symbol,market,sector].filter(Boolean).join(' · ');
  return '<span class="v108-symbol">'+v108IconHtml(Object.assign({},meta,{display_name:name}),opts.iconClass||'')+
    '<span class="v108-symbol-copy"><b>'+esc(name)+'</b>'+(sub?'<small>'+esc(sub)+'</small>':'')+'</span></span>';
}
function v108Presentation(symbol,market){
  var code=String(symbol||'').trim().toUpperCase(),mkt=String(market||'KR').toUpperCase(),key=mkt+':'+code;
  if(_v108IdentityCache[key])return Promise.resolve(_v108IdentityCache[key]);
  return Promise.all([
    fetch('/api/universe/search?q='+encodeURIComponent(code),{headers:{accept:'application/json'},cache:'no-store'}).then(function(r){return r.ok?r.json():{};}).catch(function(){return{};}),
    fetch('/api/stock/analysis?symbol='+encodeURIComponent(code)+'&market='+encodeURIComponent(mkt),{headers:{accept:'application/json'},cache:'no-store'}).then(function(r){return r.ok?r.json():{};}).catch(function(){return{};})
  ]).then(function(rs){
    var u=(rs[0].results||[]).find(function(x){return String(x.code||'').toUpperCase()===code;})||{};
    var id=((rs[1].full||{}).identity)||{};
    var display=u.name_ko||u.name||v108NameFromMap(code)||id.name||code;
    var homepage=id.homepage_url||'';
    var favicon='';
    try{ if(homepage){var x=new URL(homepage);favicon=x.origin+'/favicon.ico';} }catch(e){}
    var out={symbol:code,market:mkt,display_name:display,name_en:u.name_en||id.name||'',exchange:u.market||id.corp_class||'',sector:id.sector||'',industry:id.industry||'',logo_url:id.logo_url||'',homepage_url:homepage,favicon_url:favicon};
    _v108IdentityCache[key]=out;return out;
  });
}

/* ── V108 batch symbol presentation — final relation-node renderer ─────── */
function v108HydrateSymbolBatch(root){
  if(!root)return Promise.resolve();
  var slots=Array.from(root.querySelectorAll('.v108-symbol-slot[data-v108-symbol]'));
  if(!slots.length)return Promise.resolve();
  var symbols=[],seen={};
  slots.forEach(function(el){
    var s=String(el.dataset.v108Symbol||'').trim().toUpperCase();
    if(s&&!seen[s]){seen[s]=1;symbols.push(s);}
  });
  if(!symbols.length)return Promise.resolve();
  return fetch('/api/symbol/presentation?symbols='+encodeURIComponent(symbols.join(',')),{
    headers:{accept:'application/json'},cache:'no-store'
  }).then(function(r){if(!r.ok)throw new Error('HTTP '+r.status);return r.json();})
    .then(function(d){
      var by={};(d.items||[]).forEach(function(x){by[String(x.symbol||'').toUpperCase()]=x;});
      slots.forEach(function(el){
        var s=String(el.dataset.v108Symbol||'').toUpperCase(),meta=by[s];
        if(meta)el.innerHTML=v108SymbolHtml(meta);
      });
    }).catch(function(){});
}
function v108RelationPeerButton(p,reason){
  var market=p.market||p.analysis_market||'KR';
  var initial={symbol:p.symbol,market:market,display_name:p.name||p.symbol,sector:p.sector||''};
  return '<button type="button" class="v108-rel-peer" onclick="openMarketSymbol(\''+inlineToken(p.symbol)+'\',\''+
    esc(market)+'\')"><span class="v108-symbol-slot" data-v108-symbol="'+esc(p.symbol)+'" data-v108-market="'+esc(market)+'">'+
    v108SymbolHtml(initial)+'</span><span class="v108-rel-reason">'+esc(reason||'')+'</span></button>';
}
function v108RenderRelations(host,code){
  if(!host)return;
  var market=(typeof marketOf==='function'?marketOf(code):'KR');
  host.innerHTML='<div class="v108-rel-loading">관계지도 불러오는 중…</div>';
  v108LoadCompactRelations(code,market).then(function(d){
    if(!d||d.ok===false){host.innerHTML='<div class="note">관계 데이터를 읽지 못했습니다.</div>';return;}
    var center=d.center||{symbol:code,name:code,market:market};
    var sec=d.sector||{},own=d.ownership||{},news=d.news||{},etf=d.etf||{},linked=d.linked_ideas||{};
    var sectorPeers=sec.peers||[],ownerPeers=own.peers||[],newsPeers=news.peers||[];

    var sectorHtml=sectorPeers.length?sectorPeers.map(function(p){
      var tail=p.market_cap_usd!=null?(v108UsdCap(p.market_cap_usd)+(p.composite_score!=null?' · score '+fmtScore(p.composite_score):'')):
        (p.mcap_100m!=null?fmtNum(p.mcap_100m)+'억':'시총 미수집');
      return v108RelationPeerButton(p,(sec.label||'같은 섹터')+' · '+tail);
    }).join(''):'<div class="v108-rel-empty">'+esc(sec.blank_reason||'검증된 섹터 peer 없음')+'</div>';

    var ownerHtml=ownerPeers.length?ownerPeers.map(function(p){
      return v108RelationPeerButton(p,'공통 공시 보고자 · '+(p.shared_reporters||[]).slice(0,2).join(' / '));
    }).join(''):'<div class="v108-rel-empty">'+esc(own.blank_reason||'공통 주요주주/보고자 연결 없음')+'</div>';

    var newsHtml=newsPeers.length?newsPeers.map(function(p){
      var article=(p.articles&&p.articles[0])||{};
      return v108RelationPeerButton(p,'동일 기사 '+Number(p.shared_count||1)+'건'+(article.title?' · '+article.title:''));
    }).join(''):'<div class="v108-rel-empty">'+esc(news.blank_reason||'동일 기사로 연결된 종목 없음')+'</div>';

    var memberships=etf.memberships||[],etfSeen={},etfPeers=[];
    memberships.forEach(function(f){
      (f.peers||[]).forEach(function(p){
        var key=String(p.symbol||'').toUpperCase();if(!key)return;
        if(!etfSeen[key]){etfSeen[key]={symbol:p.symbol,name:p.name,market:p.market||'US',funds:[]};etfPeers.push(etfSeen[key]);}
        etfSeen[key].funds.push(String(f.fund_ticker||'ETF')+' '+(p.weight_pct!=null?fmtPct(p.weight_pct,{digits:2}):''));
      });
    });
    etfPeers=etfPeers.slice(0,8);
    var etfHtml=etfPeers.length?etfPeers.map(function(p){
      return v108RelationPeerButton(p,'동일 ETF · '+p.funds.slice(0,2).join(' / '));
    }).join(''):'<div class="v108-rel-empty">'+esc(etf.blank_reason||'ETF 동시보유 관계 없음')+'</div>';

    var centerMeta={symbol:center.symbol||code,market:center.market||market,display_name:center.name||center.symbol||code,sector:sec.label||''};
    host.innerHTML='<div class="v108-rel-head"><div class="v108-symbol-slot" data-v108-symbol="'+esc(centerMeta.symbol)+'" data-v108-market="'+esc(centerMeta.market)+'">'+
      v108SymbolHtml(centerMeta)+'</div><a class="v108-map-link" href="/v2?symbol='+encodeURIComponent(centerMeta.symbol)+'">섹터지도 ↗</a></div>'+
      '<div class="v108-rel-flow"><div class="v108-rel-center"><span>'+esc(centerMeta.display_name)+'</span><small>'+esc(centerMeta.symbol)+'</small></div>'+
      '<div><div class="v108-rel-group"><b>같은 섹터</b><small>'+esc(sec.source||sec.status||'MISSING')+'</small></div><div class="v108-rel-lines">'+sectorHtml+'</div></div></div>'+
      '<div class="v108-rel-secondary"><div class="v108-rel-group"><b>소유·공시 연결</b><small>'+esc(own.source||own.status||'MISSING')+'</small></div><div class="v108-rel-lines">'+ownerHtml+'</div></div>'+
      '<div class="v108-rel-secondary"><div class="v108-rel-group"><b>같은 기사에 함께 등장</b><small>'+esc(news.relation_rule||news.status||'MISSING')+' · 인과/사업관계 아님</small></div><div class="v108-rel-lines">'+newsHtml+'</div></div>'+
      '<div class="v108-rel-secondary"><div class="v108-rel-group"><b>섹터 ETF 동시보유</b><small>'+esc(etf.status||'MISSING')+' · OBSERVATION · weight 0</small></div><div class="v108-rel-lines">'+etfHtml+'</div></div>'+
      '<div class="v108-rel-meta"><span>sector peers '+sectorPeers.length+'</span><span>ownership '+ownerPeers.length+'</span><span>news '+newsPeers.length+'</span><span>ETF '+memberships.length+'</span><span>linked ideas '+Number(linked.count||0)+'</span></div>'+
      '<p class="note">표시명은 symbol_presentation.v1 정본을 사용합니다. 코드만 노출되는 경우는 이름 원장이 실제로 비어 있는 fallback뿐입니다.</p>';
    v108HydrateSymbolBatch(host);
  }).catch(function(e){host.innerHTML='<div class="note" style="color:var(--err)">관계지도 조회 실패 · '+esc(String(e))+'</div>';});
}
function v108RelationCard(code){v108RenderRelations(document.getElementById('v108RelationCard'),code);}

/* ── V108 instrument header presentation ─────────────────────────────── */
var _v108HeaderDecorated='';
function v108FetchPresentationOne(symbol){
  var code=String(symbol||'').trim().toUpperCase();
  if(!code)return Promise.resolve(null);
  return fetch('/api/symbol/presentation?symbols='+encodeURIComponent(code),{
    headers:{accept:'application/json'},cache:'no-store'
  }).then(function(r){if(!r.ok)throw new Error('HTTP '+r.status);return r.json();})
    .then(function(d){return (d.items||[])[0]||null;}).catch(function(){return null;});
}
function v108DecorateAnalysisHeader(){
  if(typeof curView==='undefined'||curView!=='analysis'||!_curAnalysisCode)return;
  var code=String(_curAnalysisCode).toUpperCase(),head=document.querySelector('#v-analysis .anl-head');
  if(!head)return;
  if(_v108HeaderDecorated===code&&head.querySelector('.v108-head-icon-slot'))return;
  v108FetchPresentationOne(code).then(function(meta){
    if(!meta||typeof curView==='undefined'||curView!=='analysis'||String(_curAnalysisCode).toUpperCase()!==code)return;
    var nm=head.querySelector('.nm'),cd=head.querySelector('.cd');
    if(nm)nm.textContent=meta.display_name||code;
    if(cd){
      var sub=[code,meta.exchange||meta.market,meta.sector].filter(Boolean).join(' · ');
      cd.textContent=sub;
    }
    var old=head.querySelector('.v108-head-icon-slot');
    if(old)old.remove();
    var slot=document.createElement('span');slot.className='v108-head-icon-slot';
    slot.innerHTML=v108IconHtml(meta,'v108-head-icon');
    head.insertBefore(slot,head.firstChild);
    _v108HeaderDecorated=code;
  });
}
if(typeof openAnalysis==='function'){
  var _v108PresentationOpenBase=openAnalysis;
  openAnalysis=function(){
    var out=_v108PresentationOpenBase.apply(this,arguments);
    setTimeout(v108DecorateAnalysisHeader,40);
    setTimeout(v108DecorateAnalysisHeader,350);
    return out;
  };
  window.openAnalysis=openAnalysis;
}
setInterval(v108DecorateAnalysisHeader,1200);

/* ── V108 shared list decorator: scan/watch/portfolio/screener/search ──── */
function v108ExtractCode(codeEl){
  var raw=String((codeEl&&codeEl.textContent)||'').trim().toUpperCase();
  var m=raw.match(/(?:^|\s)([0-9A-Z][0-9A-Z.-]{0,11})(?:\s|·|$)/);
  return m?m[1]:'';
}
function v108DecorateSymbolRows(root){
  if(!root)return;
  var changed=false;
  root.querySelectorAll('.sym').forEach(function(symEl){
    if(symEl.dataset.v108SymbolDone==='1')return;
    var codeEl=symEl.querySelector('.code');
    var code=v108ExtractCode(codeEl);
    if(!code)return;
    var rawMarket=String((codeEl&&codeEl.textContent)||'').toUpperCase();
    var market=rawMarket.indexOf('US')>=0||/[A-Z]/.test(code)?'US':'KR';
    var first='';
    for(var i=0;i<symEl.childNodes.length;i++){
      var n=symEl.childNodes[i];
      if(n.nodeType===3&&String(n.textContent||'').trim()){first=String(n.textContent).trim();break;}
    }
    var initial={symbol:code,market:market,display_name:first||v108NameFromMap(code)||code};
    symEl.innerHTML='<span class="v108-symbol-slot" data-v108-symbol="'+esc(code)+'" data-v108-market="'+market+'">'+
      v108SymbolHtml(initial)+'</span>';
    symEl.dataset.v108SymbolDone='1';
    changed=true;
  });
  if(changed)v108HydrateSymbolBatch(root);
}
var _v108DecorateTimer=0;
function v108DecorateVisibleSymbols(){
  clearTimeout(_v108DecorateTimer);
  _v108DecorateTimer=setTimeout(function(){
    ['v-scan','v-watch','v-portfolio','v-screener','v-search','v-account'].forEach(function(id){
      v108DecorateSymbolRows(document.getElementById(id));
    });
  },80);
}
var _v108Main=document.getElementById('main');
if(_v108Main){
  new MutationObserver(v108DecorateVisibleSymbols).observe(_v108Main,{childList:true,subtree:true});
}
setTimeout(v108DecorateVisibleSymbols,400);
setInterval(v108DecorateVisibleSymbols,1800);
