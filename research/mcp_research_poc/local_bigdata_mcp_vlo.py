from __future__ import annotations
import json, re, time
from pathlib import Path
import requests
ROOT=Path(__file__).resolve().parents[2]
ENV=ROOT/'env'/'trade.env'; URL='https://mcp.bigdata.com'
OUT=ROOT/'research'/'mcp_research_poc'/'output'/'local_mcp_test'
def key():
    vals=re.findall(r'^BIGDATA_API_KEY=(.+)$',ENV.read_text(encoding='utf-8',errors='ignore'),re.M)
    if len(vals)!=1: raise RuntimeError(f'expected 1 key, found {len(vals)}')
    return vals[0].strip()
def payload(r):
    if 'application/json' in r.headers.get('content-type',''): return r.json()
    xs=[]
    for line in r.text.splitlines():
        if line.startswith('data:'):
            try: xs.append(json.loads(line[5:].strip()))
            except Exception: pass
    return xs[-1] if xs else {}
def call(s,h,i,name,args):
    t=time.perf_counter(); r=s.post(URL,headers=h,json={'jsonrpc':'2.0','id':i,'method':'tools/call','params':{'name':name,'arguments':args}},timeout=60)
    return r,payload(r),time.perf_counter()-t
def main():
    s=requests.Session(); h={'x-api-key':key(),'Accept':'application/json, text/event-stream','Content-Type':'application/json'}
    t0=time.perf_counter(); init=s.post(URL,headers=h,json={'jsonrpc':'2.0','id':1,'method':'initialize','params':{'protocolVersion':'2025-03-26','capabilities':{},'clientInfo':{'name':'stockbot-v3-vlo','version':'0.1'}}},timeout=30)
    if init.status_code>=400: raise RuntimeError(f'initialize HTTP {init.status_code}')
    sid=init.headers.get('mcp-session-id'); h.update({'mcp-session-id':sid} if sid else {})
    s.post(URL,headers=h,json={'jsonrpc':'2.0','method':'notifications/initialized','params':{}},timeout=30)
    r,p,dt=call(s,h,2,'find_securities',{'query':'VLO','security_types':['COMPANY'],'listing_type':'PUBLIC'})
    text=json.dumps(p); m=re.search(r'641F17',text); entity='641F17' if m else None
    print('find_VLO_http',r.status_code,'seconds',round(dt,3),'entity_found',bool(entity))
    if not entity: print('find_payload_prefix',text[:1000]); return 3
    r2,p2,dt2=call(s,h,3,'bigdata_company_tearsheet',{'rp_entity_id':entity,'company_type':'Public','interval':'quarter','sections':['latest_earnings','analyst_estimates','analyst_ratings','financial_ratios','key_metrics']})
    print('tearsheet_http',r2.status_code,'seconds',round(dt2,3),'payload_ok',bool(p2))
    OUT.mkdir(parents=True,exist_ok=True); out=OUT/'VLO.json'
    out.write_text(json.dumps({'find':p,'tearsheet':p2},ensure_ascii=False,indent=2),encoding='utf-8')
    print('saved',out); print('total_seconds',round(time.perf_counter()-t0,3)); print('RESULT','PASS' if r2.status_code<400 and p2 else 'FAIL')
    return 0
if __name__=='__main__': raise SystemExit(main())
