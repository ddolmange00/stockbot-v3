from __future__ import annotations
import json,re,time,concurrent.futures as cf
from pathlib import Path
import requests
ROOT=Path(__file__).resolve().parents[2]; ENV=ROOT/'env'/'trade.env'; URL='https://mcp.bigdata.com'
SRC=ROOT/'research'/'mcp_research_poc'/'output'/'runs'/'2026-09-17'/'research_records.json'
METRICS=['PRICE','PRICE_CHANGE_1D','EPS','EPS_ESTIMATE','EPS_SURPRISE','PRICE_TARGET','SENTIMENT','MARKET_CAP']; BATCH=100
def key():
 v=re.findall(r'^BIGDATA_API_KEY=(.+)$',ENV.read_text(encoding='utf-8',errors='ignore'),re.M); return v[0].strip()
def parse(r):
 if 'application/json' in r.headers.get('content-type',''): return r.json()
 xs=[]
 for x in r.text.splitlines():
  if x.startswith('data:'):
   try: xs.append(json.loads(x[5:].strip()))
   except: pass
 return xs[-1] if xs else {}
def ids():
 d=json.loads(SRC.read_text(encoding='utf-8')); out=[]
 for x in d['records']:
  e=x.get('rp_entity_id') or (x.get('research') or {}).get('rp_entity_id')
  if e and e not in out: out.append(e)
 return out
def one(chunk,k,n):
 s=requests.Session(); h={'x-api-key':k,'Accept':'application/json, text/event-stream','Content-Type':'application/json'}
 r=s.post(URL,headers=h,json={'jsonrpc':'2.0','id':1,'method':'initialize','params':{'protocolVersion':'2025-03-26','capabilities':{},'clientInfo':{'name':f'bulk839-{n}','version':'0.1'}}},timeout=30); sid=r.headers.get('mcp-session-id'); h.update({'mcp-session-id':sid} if sid else {})
 s.post(URL,headers=h,json={'jsonrpc':'2.0','method':'notifications/initialized','params':{}},timeout=30)
 body={'jsonrpc':'2.0','id':2,'method':'tools/call','params':{'name':'bigdata_portfolio_tearsheet','arguments':{'rp_entity_ids':chunk,'metrics':METRICS}}}; t=time.perf_counter()
 try: rr=s.post(URL,headers=h,json=body,timeout=180); p=parse(rr); txt=json.dumps(p,ensure_ascii=False); found=sum(e in txt for e in chunk); return {'batch':n,'requested':len(chunk),'found':found,'http':rr.status_code,'seconds':time.perf_counter()-t,'ok':rr.status_code<400 and found==len(chunk),'payload':p}
 except Exception as e: return {'batch':n,'requested':len(chunk),'found':0,'http':None,'seconds':time.perf_counter()-t,'ok':False,'error':repr(e)}
def run(chunks,k,c):
 t=time.perf_counter()
 if c==1: rows=[one(x,k,i) for i,x in enumerate(chunks)]
 else:
  with cf.ThreadPoolExecutor(max_workers=c) as ex: rows=list(ex.map(lambda z:one(z[1],k,z[0]),enumerate(chunks)))
 return rows,time.perf_counter()-t
def main():
 allids=ids(); chunks=[allids[i:i+BATCH] for i in range(0,len(allids),BATCH)]; k=key(); outdir=ROOT/'research'/'mcp_research_poc'/'output'/'local_mcp_test'/'bulk839'; outdir.mkdir(parents=True,exist_ok=True)
 print('UNIQUE_RESOLVED_IDS',len(allids),'BATCHES',len(chunks),'NOTE: current source has resolved IDs, not all 839')
 summary={}
 for c in [1,2,4]:
  rows,sec=run(chunks,k,c); clean=[{x:y for x,y in r.items() if x!='payload'} for r in rows]; ok=sum(r['ok'] for r in rows); found=sum(r['found'] for r in rows)
  summary[str(c)]={'seconds':sec,'ok_batches':ok,'found':found,'rows':clean}; print('CONCURRENCY',c,'seconds',round(sec,3),'batches',ok,'/',len(chunks),'found',found,'/',len(allids));
  for r in clean: print(r)
 (outdir/'summary.json').write_text(json.dumps(summary,ensure_ascii=False,indent=2),encoding='utf-8'); print('saved',outdir/'summary.json')
if __name__=='__main__': main()
