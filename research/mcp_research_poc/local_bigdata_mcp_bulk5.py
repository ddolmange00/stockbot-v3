from __future__ import annotations
import json,re,time
from pathlib import Path
import requests
ROOT=Path(__file__).resolve().parents[2]; ENV=ROOT/'env'/'trade.env'; URL='https://mcp.bigdata.com'
IDS=['641F17','D8442A','E09E2B','228D42','0157B1']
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
def main():
    s=requests.Session(); h={'x-api-key':key(),'Accept':'application/json, text/event-stream','Content-Type':'application/json'}; t0=time.perf_counter()
    init=s.post(URL,headers=h,json={'jsonrpc':'2.0','id':1,'method':'initialize','params':{'protocolVersion':'2025-03-26','capabilities':{},'clientInfo':{'name':'stockbot-bulk5','version':'0.1'}}},timeout=30)
    sid=init.headers.get('mcp-session-id'); h.update({'mcp-session-id':sid} if sid else {})
    s.post(URL,headers=h,json={'jsonrpc':'2.0','method':'notifications/initialized','params':{}},timeout=30)
    body={'jsonrpc':'2.0','id':2,'method':'tools/call','params':{'name':'bigdata_portfolio_tearsheet','arguments':{'rp_entity_ids':IDS,'metrics':METRICS}}}
    t=time.perf_counter(); r=s.post(URL,headers=h,json=body,timeout=60); dt=time.perf_counter()-t; p=parse(r)
    text=json.dumps(p,ensure_ascii=False); found={x:(x in text) for x in IDS}
    print('bulk_http',r.status_code,'seconds',round(dt,3)); print('requested',len(IDS),'entity_ids_found',sum(found.values()),'/',len(IDS)); print('found_map',found)
    out=ROOT/'research'/'mcp_research_poc'/'output'/'local_mcp_test'/'bulk5.json'; out.parent.mkdir(parents=True,exist_ok=True)
    out.write_text(json.dumps(p,ensure_ascii=False,indent=2),encoding='utf-8'); print('saved',out)
    print('total_seconds',round(time.perf_counter()-t0,3)); ok=r.status_code<400 and bool(p) and sum(found.values())==len(IDS); print('RESULT','PASS' if ok else 'FAIL')
if __name__=='__main__': main()
