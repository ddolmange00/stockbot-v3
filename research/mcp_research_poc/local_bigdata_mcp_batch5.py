from __future__ import annotations
import json,re,time,concurrent.futures as cf
from pathlib import Path
import requests
ROOT=Path(__file__).resolve().parents[2]; ENV=ROOT/'env'/'trade.env'
URL='https://mcp.bigdata.com'; SYMBOLS=['VLO','AAPL','NVDA','MSFT','AMZN']
OUT=ROOT/'research'/'mcp_research_poc'/'output'/'local_mcp_test'/'batch5'
def load_key():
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
def rpc(s,h,i,name,args):
    t=time.perf_counter(); r=s.post(URL,headers=h,json={'jsonrpc':'2.0','id':i,'method':'tools/call','params':{'name':name,'arguments':args}},timeout=60)
    return r,parse(r),time.perf_counter()-t
def session(key):
    s=requests.Session(); h={'x-api-key':key,'Accept':'application/json, text/event-stream','Content-Type':'application/json'}
    r=s.post(URL,headers=h,json={'jsonrpc':'2.0','id':1,'method':'initialize','params':{'protocolVersion':'2025-03-26','capabilities':{},'clientInfo':{'name':'stockbot-batch5','version':'0.1'}}},timeout=30)
    if r.status_code>=400: raise RuntimeError(f'init {r.status_code}')
    sid=r.headers.get('mcp-session-id'); h.update({'mcp-session-id':sid} if sid else {})
    s.post(URL,headers=h,json={'jsonrpc':'2.0','method':'notifications/initialized','params':{}},timeout=30)
    return s,h
def one(symbol,key):
    s,h=session(key); r,p,find_s=rpc(s,h,2,'find_securities',{'query':symbol,'security_types':['COMPANY'],'listing_type':'PUBLIC'})
    eid=None
    try:
        content=((p.get('result') or {}).get('content') or [])
        inner=json.loads(content[0]['text']) if content else []
        results=(inner[0].get('results') or []) if inner else []
        hit=next((x for x in results if f'XNYS:{symbol}' in (x.get('listing_values') or []) or f'XNAS:{symbol}' in (x.get('listing_values') or [])), None)
        eid=(hit or (results[0] if results else {})).get('id')
    except Exception: pass
    if not eid: return {'symbol':symbol,'ok':False,'find_s':find_s,'error':'entity_not_found'}
    args={'rp_entity_id':eid,'company_type':'Public','interval':'quarter','sections':['latest_earnings','analyst_estimates','analyst_ratings','financial_ratios','key_metrics']}
    r2,p2,tear_s=rpc(s,h,3,'bigdata_company_tearsheet',args)
    return {'symbol':symbol,'entity_id':eid,'ok':r2.status_code<400 and bool(p2),'find_s':find_s,'tear_s':tear_s,'payload':p2}
def run(mode,key):
    t=time.perf_counter()
    if mode=='serial': rows=[one(x,key) for x in SYMBOLS]
    else:
        with cf.ThreadPoolExecutor(max_workers=5) as ex: rows=list(ex.map(lambda x:one(x,key),SYMBOLS))
    return rows,time.perf_counter()-t
def main():
    key=load_key(); OUT.mkdir(parents=True,exist_ok=True); summary={}
    for mode in ['serial','parallel']:
        rows,secs=run(mode,key); clean=[{k:v for k,v in x.items() if k!='payload'} for x in rows]
        summary[mode]={'seconds':secs,'ok':sum(x['ok'] for x in rows),'rows':clean}
        (OUT/f'{mode}.json').write_text(json.dumps(rows,ensure_ascii=False,indent=2),encoding='utf-8')
        print('\n',mode.upper(),'total_seconds',round(secs,3),'PASS',sum(x['ok'] for x in rows),'/',len(rows))
        for x in clean: print(x)
    speed=summary['serial']['seconds']/summary['parallel']['seconds'] if summary['parallel']['seconds'] else None
    print('\nSPEEDUP',round(speed,2) if speed else None,'x')
    print('RESULT','PASS' if summary['parallel']['ok']==5 else 'FAIL')
    (OUT/'summary.json').write_text(json.dumps(summary,ensure_ascii=False,indent=2),encoding='utf-8')
if __name__=='__main__': main()
