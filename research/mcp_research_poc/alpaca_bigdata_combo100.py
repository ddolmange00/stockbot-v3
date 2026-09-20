from pathlib import Path
import re,time,json,requests,concurrent.futures as cf
ROOT=Path(__file__).resolve().parents[2]; ENV=ROOT/'env'/'trade.env'
SRC=ROOT/'research'/'mcp_research_poc'/'output'/'runs'/'2026-09-17'/'research_records.json'
def env(name):
 t=ENV.read_text(encoding='utf-8',errors='ignore'); m=re.search(rf'^{name}=(.+)$',t,re.M)
 return m.group(1).strip().strip('"') if m else None
def records100():
 d=json.loads(SRC.read_text(encoding='utf-8')); out=[]
 for x in d['records']:
  sym=x.get('symbol') or x.get('ticker'); eid=x.get('rp_entity_id') or (x.get('research') or {}).get('rp_entity_id')
  if sym and eid and sym not in [z[0] for z in out]: out.append((sym,eid))
  if len(out)==100: break
 return out
def alpaca(syms):
 h={'APCA-API-KEY-ID':env('ALPACA_API_KEY'),'APCA-API-SECRET-KEY':env('ALPACA_SECRET_KEY')}; t=time.perf_counter()
 r=requests.get('https://data.alpaca.markets/v2/stocks/snapshots',headers=h,params={'symbols':','.join(syms),'feed':'iex'},timeout=60); j=r.json()
 return {'http':r.status_code,'sec':time.perf_counter()-t,'found':sum(s in j for s in syms),'requested':len(syms)}
def bigdata(ids):
 k=env('BIGDATA_API_KEY'); h={'x-api-key':k,'Accept':'application/json, text/event-stream','Content-Type':'application/json'}; s=requests.Session()
 init=s.post('https://mcp.bigdata.com',headers=h,json={'jsonrpc':'2.0','id':1,'method':'initialize','params':{'protocolVersion':'2025-03-26','capabilities':{},'clientInfo':{'name':'combo100','version':'0.1'}}},timeout=30); sid=init.headers.get('mcp-session-id'); h.update({'mcp-session-id':sid} if sid else {}); s.post('https://mcp.bigdata.com',headers=h,json={'jsonrpc':'2.0','method':'notifications/initialized','params':{}},timeout=30)
 body={'jsonrpc':'2.0','id':2,'method':'tools/call','params':{'name':'bigdata_portfolio_tearsheet','arguments':{'rp_entity_ids':ids,'metrics':['PRICE','PRICE_CHANGE_1D','EPS','EPS_ESTIMATE','EPS_SURPRISE','PRICE_TARGET','SENTIMENT','MARKET_CAP']}}}; t=time.perf_counter(); r=s.post('https://mcp.bigdata.com',headers=h,json=body,timeout=180); text=r.text
 return {'http':r.status_code,'sec':time.perf_counter()-t,'found':sum(i in text for i in ids),'requested':len(ids)}
def main():
 rec=records100(); syms=[x[0] for x in rec]; ids=[x[1] for x in rec]; print('paired_records',len(rec)); t=time.perf_counter()
 with cf.ThreadPoolExecutor(max_workers=2) as ex:
  fa=ex.submit(alpaca,syms); fb=ex.submit(bigdata,ids); a=fa.result(); b=fb.result()
 total=time.perf_counter()-t; print('ALPACA',a); print('BIGDATA',b); print('COMBINED_SECONDS',round(total,3)); print('RESULT','PASS' if a['found']==100 and b['found']==100 else 'FAIL')
if __name__=='__main__':main()
