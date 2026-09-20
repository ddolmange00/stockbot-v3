from __future__ import annotations
import json,re,time
from pathlib import Path
import requests
ROOT=Path(__file__).resolve().parents[2]; ENV=ROOT/'env'/'trade.env'; URL='https://mcp.bigdata.com'
SRC=ROOT/'research'/'mcp_research_poc'/'output'/'runs'/'2026-09-17'/'research_records.json'
METRICS=['PRICE','PRICE_CHANGE_1D','EPS','EPS_ESTIMATE','EPS_SURPRISE','PRICE_TARGET','SENTIMENT','MARKET_CAP']
def key():
    v=re.findall(r'^BIGDATA_API_KEY=(.+)$',ENV.read_text(encoding='utf-8',errors='ignore'),re.M)
    if len(v)!=1: raise RuntimeError(f'expected 1 key, found {len(v)}')
    return v[0].strip()
def parse(r):
    if 'application/json' in r.headers.get('content-type',''): return r.json()
    xs=[]
    for x in r.text.splitlines():
        if x.startswith('data:'):
            try: xs.append(json.loads(x[5:].strip()))
            except: pass
    return xs[-1] if xs else {}
def ids100():
    d=json.loads(SRC.read_text(encoding='utf-8')); ids=[]
    for x in d['records']:
        eid=x.get('rp_entity_id') or (x.get('research') or {}).get('rp_entity_id')
        if eid and eid not in ids: ids.append(eid)
        if len(ids)==100: break
    if len(ids)!=100: raise RuntimeError(f'only {len(ids)} entity ids found')
    return ids
def main():
    ids=ids100(); s=requests.Session(); h={'x-api-key':key(),'Accept':'application/json, text/event-stream','Content-Type':'application/json'}; t0=time.perf_counter()
    init=s.post(URL,headers=h,json={'jsonrpc':'2.0','id':1,'method':'initialize','params':{'protocolVersion':'2025-03-26','capabilities':{},'clientInfo':{'name':'stockbot-bulk100','version':'0.1'}}},timeout=30)
    sid=init.headers.get('mcp-session-id'); h.update({'mcp-session-id':sid} if sid else {})
    s.post(URL,headers=h,json={'jsonrpc':'2.0','method':'notifications/initialized','params':{}},timeout=30)
    body={'jsonrpc':'2.0','id':2,'method':'tools/call','params':{'name':'bigdata_portfolio_tearsheet','arguments':{'rp_entity_ids':ids,'metrics':METRICS}}}
    t=time.perf_counter(); r=s.post(URL,headers=h,json=body,timeout=180); dt=time.perf_counter()-t; p=parse(r); text=json.dumps(p,ensure_ascii=False)
    found=sum(eid in text for eid in ids); print('bulk_http',r.status_code,'seconds',round(dt,3)); print('requested',len(ids),'entity_ids_found',found,'/',len(ids)); print('response_chars',len(text))
    out=ROOT/'research'/'mcp_research_poc'/'output'/'local_mcp_test'/'bulk100.json'; out.parent.mkdir(parents=True,exist_ok=True); out.write_text(json.dumps(p,ensure_ascii=False,indent=2),encoding='utf-8')
    print('saved',out); print('total_seconds',round(time.perf_counter()-t0,3)); print('RESULT','PASS' if r.status_code<400 and found==100 else 'FAIL')
if __name__=='__main__': main()
