"""Opt-in two-owned-endpoint diagnostic. No application login, external
signaling server, guessed ports, scans, firewall changes, or persistent service.
Only the project's existing STUN servers and exact peer-observed candidates.
Returns authenticated UDP reachability, NOT a successful QUIC session.
"""
from __future__ import annotations
import argparse,binascii,hashlib,hmac,ipaddress,json,os,secrets,select,socket,struct,time
from pathlib import Path
SERVERS=[("stun.cloudflare.com",3478),("stun.l.google.com",19302),("stun.antisip.com",3478),("stun.nextcloud.com",443)]
COOKIE=b"\x21\x12\xa4\x42";DOMAIN=b"ZZLink/QUIC/probe-v2\0";MTU=1200;SMALL=len(DOMAIN)+66+32
def public(a):
    try:return 1024<=int(a[1])<=65535 and ipaddress.ip_address(a[0]).version==4 and ipaddress.ip_address(a[0]).is_global
    except (ValueError,TypeError,IndexError):return False
def mac(key,b):return hmac.new(key,b,hashlib.sha256).digest()
def atomic(p,obj):
    t=p.with_suffix(".tmp");t.write_text(json.dumps(obj),encoding="utf8");os.replace(t,p)
def req(tx):return struct.pack("!HH",1,0)+COOKIE+tx
def mapped(data,tx):
    if len(data)<20 or data[:2]!=b"\x01\x01" or data[4:8]!=COOKIE or data[8:20]!=tx or int.from_bytes(data[2:4],"big")+20!=len(data):return None
    i=20
    while i+4<=len(data):
        typ,n=struct.unpack_from("!HH",data,i);v=data[i+4:i+4+n];i+=4+(n+3)//4*4
        if len(v)!=n or i>len(data):return None
        if typ==0x20 and len(v)==8 and v[:2]==b"\0\x01":
            a=(socket.inet_ntoa(bytes(x^y for x,y in zip(v[4:],COOKIE))),int.from_bytes(v[2:4],"big")^0x2112)
            return a if public(a) else None
    return None
def resolve():
    result=[]
    for name,port in SERVERS:
        try:
            for x in socket.getaddrinfo(name,port,socket.AF_INET,socket.SOCK_DGRAM):
                a=x[4]
                if ipaddress.ip_address(a[0]).is_global:
                    if a not in result:result.append(a)
                    break
        except OSError:pass
    if not result:raise RuntimeError("no existing STUN endpoints available")
    return result
def gather(socks,targets,window=1.5):
    query={(i,a):secrets.token_bytes(12) for i,targets_i in enumerate(targets) for a in targets_i}
    got={};start=time.monotonic();deadline=start+window;retry=start+.5
    for (i,a),tx in query.items():
        try:socks[i].sendto(req(tx),a)
        except OSError:pass
    while time.monotonic()<deadline and len(got)<len(query):
        if retry is not None and time.monotonic()>=retry:
            for (i,a),tx in query.items():
                if (i,a) not in got:
                    try:socks[i].sendto(req(tx),a)
                    except OSError:pass
            retry=None
        ready,_,_=select.select(socks,[],[],max(0,min(.05,deadline-time.monotonic())))
        for sk in ready:
            try:data,from_=sk.recvfrom(1400)
            except OSError:continue
            i=socks.index(sk);tx=query.get((i,from_))
            if tx and (a:=mapped(data,tx)):got[(i,from_)]=a
    return [sorted(set(a for (j,_),a in got.items() if j==i)) for i in range(len(socks))]
def attribute(typ,val):return struct.pack("!HH",typ,len(val))+val+b"\0"*((-len(val))%4)
def header(typ,tx):return struct.pack("!HH",typ,0)+COOKIE+tx
def length(data,end):return data[:2]+struct.pack("!H",end-20)+data[4:]
def stun_frame(key,role,kind,n,from_=None):
    tx=n[:12];request=kind in (1,3)
    out=header(1 if request else 0x101,tx)
    if request:out+=attribute(6,f"zzlink-{role}".encode())
    else:
        ip,port=from_;v=b"\0\x01"+struct.pack("!H",port^0x2112)+bytes(x^y for x,y in zip(socket.inet_aton(ip),COOKIE));out+=attribute(0x20,v)
    if kind>=3:out+=attribute(0x26,b"\0"*(MTU-len(out)-4-36-8))
    out=length(out,len(out)+36);out+=attribute(0x1C,mac(key,out));out=length(out,len(out)+8)
    return out+attribute(0x8028,struct.pack("!I",binascii.crc32(out)^0x5354554e))
def stun_parse(key,remote_role,data):
    if len(data)<76 or len(data)>MTU or len(data)%4 or data[4:8]!=COOKIE or int.from_bytes(data[2:4],"big")+20!=len(data):return None
    typ=int.from_bytes(data[:2],"big")
    if typ not in (1,0x101):return None
    off=20;primary=False;pad=False;integrity=False
    while off+4<=len(data):
        k,n=struct.unpack_from("!HH",data,off);v=data[off+4:off+4+n];nxt=off+4+(n+3)//4*4
        if len(v)!=n or nxt>len(data):return None
        if typ==1 and k==6 and not primary and v==f"zzlink-{remote_role}".encode():primary=True
        elif typ==0x101 and k==0x20 and not primary and n==8 and v[:2]==b"\0\x01":primary=True
        elif k==0x26 and primary and not pad and not integrity and len(data)==MTU and not any(v):pad=True
        elif k==0x1C and primary and not integrity and n==32 and hmac.compare_digest(v,mac(key,length(data[:off],nxt))):integrity=True
        elif k==0x8028 and primary and integrity and n==4 and nxt==len(data) and pad==(len(data)==MTU) and int.from_bytes(v,"big")==binascii.crc32(data[:off])^0x5354554e:
            return (1 if typ==1 else 2)+(2 if pad else 0),data[8:20]+bytes(20)
        else:return None
        off=nxt
    return None
def custom_frame(key,attempt,role,kind,n):
    out=DOMAIN+attempt+bytes([role,kind])+n
    if kind>=3:out+=bytes(MTU-32-len(out))
    return out+mac(key,out)
def custom_parse(key,attempt,role,data):
    if len(data) not in (SMALL,MTU) or not data.startswith(DOMAIN+attempt+bytes([role])):return None
    i=len(DOMAIN)+33;kind=data[i]
    if kind not in (1,2,3,4) or (kind>=3)!=(len(data)==MTU):return None
    if not hmac.compare_digest(data[-32:],mac(key,data[:-32])):return None
    return kind,data[i+1:i+33]
def pair(role,local,remote,n):return local*n+remote if role==1 else remote*n+local
def probe(socks,peer,role,secret,session,attempt,window):
    n=len(socks);states=[];keys=[]
    for i,sk in enumerate(socks):
        d=[]
        for j in [i]+[x for x in range(n) if x!=i]:
            for a in peer[j]:
                a=tuple(a);assert public(a);d.append({"j":j,"a":a,"seen":[False,False],"ack":[False,False],"checks":0,"padded":0})
        states.append(d);keys.append([mac(secret,DOMAIN+session+attempt+bytes([0xc0|pair(role,i,j,n)])) for j in range(n)])
    learned=[set() for _ in socks];out=[{} for _ in socks];sent=[0]*n;received=[0]*n;auth=[0]*n;stun_resp=[0]*n
    schedule=[time.monotonic()]*n;cursor=[0]*n;deadline=time.monotonic()+window;limit=32 if window<=3 else 64
    while time.monotonic()<deadline:
        now=time.monotonic()
        for i,sk in enumerate(socks):
            ss=states[i]
            if not ss or sent[i]>=limit or now<schedule[i]:continue
            # Pick real small-proof candidate first.
            preferred=None
            for q,v in enumerate(ss):
                if v["seen"][0] and v["ack"][0] and not(v["seen"][1] and v["ack"][1]) and v["padded"]<4:preferred=q;break
            q=preferred if preferred is not None else (0 if sent[i]<2 else cursor[i]%len(ss));cursor[i]+=1
            v=ss[q];j=v["j"];a=v["a"]
            kind=3 if v["seen"][0] and v["ack"][0] and v["padded"]<4 else 1
            if kind==3:v["padded"]+=1
            std=v["checks"]%2==0;v["checks"]+=1
            nonce=secrets.token_bytes(12)+bytes(20) if std else secrets.token_bytes(32)
            data=stun_frame(keys[i][j],role,kind,nonce) if std else custom_frame(keys[i][j],attempt,role,kind,nonce)
            out[i][(std,nonce)]=(j,a,kind);sent[i]+=1;schedule[i]=now+(.055 if sent[i]<=8 else .085 if sent[i]<=20 else .13)
            try:sk.sendto(data,a)
            except OSError:pass
        r,_,_=select.select(socks,[],[],min(.02,max(0,deadline-time.monotonic())))
        for sk in r:
            i=socks.index(sk)
            try:data,source=sk.recvfrom(1201)
            except OSError:continue
            received[i]+=1
            if received[i]>256:continue
            if not public(source):continue
            parsed=None
            for j,group in enumerate(peer):
                if not any(a[0]==source[0] for a in group):continue
                value=stun_parse(keys[i][j],3-role,data)
                if value:parsed=(j,*value,True);break
                value=custom_parse(keys[i][j],attempt,3-role,data)
                if value:parsed=(j,*value,False);break
            if not parsed:continue
            j,kind,nonce,std=parsed;auth[i]+=1
            v=None
            for x in states[i]:
                if x["j"]==j and x["a"]==source:v=x;break
            if v is None:
                if kind!=1 or j in learned[i]:continue
                learned[i].add(j);v={"j":j,"a":source,"seen":[False,False],"ack":[False,False],"checks":0,"padded":0};states[i].append(v)
            if kind in (1,3):
                v["seen"][kind//2]=True
                data=stun_frame(keys[i][j],role,kind+1,nonce,source) if std else custom_frame(keys[i][j],attempt,role,kind+1,nonce)
                try:sk.sendto(data,source)
                except OSError:pass
            else:
                x=out[i].pop((std,nonce),None)
                if x==(j,source,kind-1):
                    v["ack"][(kind-1)//2]=True
                    if std:stun_resp[i]+=1
    pairs=sorted({pair(role,i,v["j"],n) for i,ss in enumerate(states) for v in ss if all(v["seen"]) and all(v["ack"])})
    return {"role":role,"slots":n,"window_s":window,"sent":sent,"received":received,"authenticated":auth,"stun_authenticated_responses":stun_resp,"both_sizes_verified_pairs":pairs,"note":"UDP proof only; does not establish QUIC"}
def main():
    p=argparse.ArgumentParser();p.add_argument("--self-test",action="store_true");p.add_argument("--dir");p.add_argument("--role",type=int,choices=[1,2]);p.add_argument("--slots",type=int,choices=[2,4],default=4);p.add_argument("--window",type=float,choices=[2.8,6.0],default=2.8);args=p.parse_args()
    if args.self_test:
        key=bytes([17])*32;n=bytes(range(12))+bytes(20);attempt=bytes(32)
        expected="000100382112a442000102030405060708090a0b000600087a7a6c696e6b2d31001c0020d1e1c0cfc870e3d142dd1de0f3ff5498bb79ab6c6d312c884370fe7c38c6d8ce80280004a939943c"
        assert stun_frame(key,1,1,n).hex()==expected
        for kind in (1,2,3,4):
            data=stun_frame(key,1,kind,n,("127.0.0.1",1234))
            assert stun_parse(key,1,data)==(kind,n)
            assert stun_parse(bytes(32),1,data) is None
            assert (len(data)==1200)==(kind>=3)
            data=custom_frame(key,attempt,1,kind,n)
            assert custom_parse(key,attempt,1,data)==(kind,n)
        print("WAN diagnostic wire self-test PASS");return
    if args.dir is None or args.role is None:p.error("--dir and --role required")
    directory=Path(args.dir);directory.mkdir(parents=True,exist_ok=True)
    ready_path=directory/"ready.json";plan_path=directory/"plan.json";result_path=directory/"result.json"
    if any(x.exists() for x in (ready_path,plan_path,result_path)):raise RuntimeError("use a fresh test directory")
    servers=resolve()
    route=socket.socket(socket.AF_INET,socket.SOCK_DGRAM);route.connect(servers[0]);local=route.getsockname()[0];route.close()
    socks=[socket.socket(socket.AF_INET,socket.SOCK_DGRAM) for _ in range(args.slots)]
    for sk in socks:sk.bind((local,0));sk.setblocking(False)
    targets=[servers,servers]+[[servers[i%len(servers)]] for i in range(args.slots-2)]
    nonce=secrets.token_hex(16);addresses=gather(socks,targets)
    if not any(addresses):raise RuntimeError("no STUN observations")
    atomic(ready_path,{"role":args.role,"nonce":nonce,"addresses":addresses,"at_ms":int(time.time()*1000)})
    deadline=time.monotonic()+180;last=time.monotonic()
    try:
        while time.monotonic()<deadline:
            if plan_path.exists():
                plan=json.loads(plan_path.read_text(encoding="utf8"))
                if plan["nonce"]!=nonce or plan["local_addresses"]!=json.loads(json.dumps(addresses)):raise RuntimeError("stale test plan")
                peer=plan["peer_addresses"]
                if len(peer)!=args.slots or any(len(x)>4 for x in peer) or any(not public(a) for group in peer for a in group):raise RuntimeError("invalid peer candidates")
                start=plan["start_ms"]/1000
                if start-time.time()<-0.25 or start-time.time()>60:raise RuntimeError("invalid synchronized start")
                while time.time()<start:time.sleep(max(0,min(.02,start-time.time())))
                result=probe(socks,peer,args.role,bytes.fromhex(plan["secret"]),bytes.fromhex(plan["session"]),bytes.fromhex(plan["attempt"]),args.window)
                atomic(result_path,result);print(json.dumps(result));return
            if time.monotonic()-last>4:
                fresh=gather(socks,targets,1.2)
                if fresh!=addresses:
                    addresses=fresh;atomic(ready_path,{"role":args.role,"nonce":nonce,"addresses":addresses,"at_ms":int(time.time()*1000)})
                last=time.monotonic()
            time.sleep(.1)
        raise RuntimeError("peer plan timeout")
    finally:
        for sk in socks:sk.close()
        for path in (ready_path,plan_path):
            try:path.unlink()
            except FileNotFoundError:pass
if __name__=="__main__":main()
