from pathlib import Path
import re,time,requests,concurrent.futures as cf
ROOT=Path(__file__).resolve().parents[2]; ENV=ROOT/'env'/'trade.env'
def env(n):
 t=ENV.read_text(encoding='utf-8',errors='ignore'); m=re.search(rf'^{n}=(.+)$',t,re.M); return m.group(1).strip().strip('"')
H={'APCA-API-KEY-ID':env('ALPACA_API_KEY'),'APCA-API-SECRET-KEY':env('ALPACA_SECRET_KEY')}
def req(i):
 t=time.perf_counter(); r=requests.get('https://data.alpaca.markets/v2/stocks/snapshots',headers=H,params={'symbols':'AAPL,MSFT,NVDA,AMZN,META','feed':'iex'},timeout=30)
 return r.status_code,time.perf_counter()-t,{k:v for k,v in r.headers.items() if k.lower().startswith('x-ratelimit')}
def burst(n,workers):
 t=time.perf_counter()
 with cf.ThreadPoolExecutor(max_workers=workers) as ex: rows=list(ex.map(req,range(n)))
 codes={}; [codes.__setitem__(c,codes.get(c,0)+1) for c,_,_ in rows]
 hdr=next((h for _,_,h in rows if h),{})
 print('BURST',n,'workers',workers,'wall',round(time.perf_counter()-t,3),'codes',codes,'rate_headers',hdr)
 return rows
def main():
 print('NOTE official Basic historical limit=200/min; probing safely below/around ceiling')
 for n,w in [(10,5),(25,10),(50,20)]:
  rows=burst(n,w)
  if any(c==429 for c,_,_ in rows): print('429_HIT stopping'); break
  time.sleep(2)
 print('DONE')
if __name__=='__main__':main()
