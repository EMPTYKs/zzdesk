//! Authenticated candidate matrix. This child module is activated only by a
//! current owner-bound bilateral capability exchange. Legacy v2 keeps its
//! existing matching-slot proof and transport.
use super::*;

pub(super) const PAIRS: usize = MAX_SOCKETS * MAX_SOCKETS;
const MATRIX_PAIR_KEY: u8 = 0x80;

fn pair(role: u8, local: usize, remote: usize) -> usize {
    if role == 1 {
        local * MAX_SOCKETS + remote
    } else {
        remote * MAX_SOCKETS + local
    }
}

struct PeerPath {
    group: usize,
    proof: PathState,
    checks: u8,
    triggered_once:bool,
    provisional_ip:Option<ProvisionalIp>,
}

// A previously unseen public source is only eligible for a small bounded
// challenge if the peer's signed observations show multiple egress IPs.
// Authentication alone is not proof of source ownership. Until a fresh
// challenge returns from this exact source, enforce a strict byte cap and
// no Initial-sized traffic. All tests still use the original 32-send window.
#[derive(Default)]
struct ProvisionalIp {
    received:usize,
    sent:usize,
    checks:u8,
    replies:u8,
}
impl ProvisionalIp {
    fn receive(&mut self,n:usize){self.received=self.received.saturating_add(n);}
    fn reserve(&mut self,n:usize,reply:bool)->bool{
        let count=if reply{&mut self.replies}else{&mut self.checks};
        if *count>=2||self.sent.saturating_add(n)>self.received.saturating_mul(3){return false;}
        *count+=1;self.sent=self.sent.saturating_add(n);true
    }
}
fn multiple_egress_ips(remote:&Description,group:usize)->bool{
    let mut addresses=remote.addresses.iter().filter(|a|a.slot as usize==group).map(|a|a.addr.ip());
    let Some(first)=addresses.next()else{return false;};
    addresses.any(|ip|ip!=first)
}

struct SocketProof {
    socket: UdpSocket,
    network: NetworkPin,
    verified: [Option<(SocketAddr, Duration)>; PAIRS],
}

pub(super) struct CandidateMatrix {
    sockets: [Option<SocketProof>; MAX_SOCKETS],
    role: u8,
}

impl CandidateMatrix {
    pub(super) fn samples(&self) -> [u16; PAIRS] {
        std::array::from_fn(|p| {
            self.sockets
                .iter()
                .flatten()
                .find_map(|s| s.verified[p].map(|(_, r)| rtt_ms(r)))
                .unwrap_or(0)
        })
    }
    // Peer readiness travels over the authenticated existing relay. A
    // locally proven socket must keep responding to exact, authenticated
    // late requests until that control exchange completes, even if every
    // local slot settled early. No new probing, no new endpoint learning,
    // no added control deadline and no background task after nomination.
    pub(super) async fn wait_for_control<T>(
        &self,creds:&Credentials,attempt:Id,
        control:impl std::future::Future<Output=ResultType<T>>,
    )->ResultType<T>{
        tokio::pin!(control);
        let mut enabled:[bool;MAX_SOCKETS]=std::array::from_fn(|i|
            self.sockets[i].as_ref().is_some_and(|s|s.verified.iter().any(Option::is_some)));
        let mut a=[0;PROBE_MTU+1];
        let mut b=[0;PROBE_MTU+1];
        let mut received=0u16;
        let mut replies=0u8;
        let mut icmp=[0u8;MAX_SOCKETS];
        loop {
            if received>=128||replies>=64||!enabled.iter().any(|x|*x){
                return control.await;
            }
            let (slot,outcome)=tokio::select!{biased;
                answer=&mut control=>return answer,
                r=async{self.sockets[0].as_ref().unwrap().socket.recv_from(&mut a).await},if enabled[0]=>(0,r),
                r=async{self.sockets[1].as_ref().unwrap().socket.recv_from(&mut b).await},if enabled[1]=>(1,r),
            };
            let(n,from)=match outcome{
                Ok(x)=>x,
                Err(e) if retryable_candidate_icmp(&e,&mut icmp[slot])=>continue,
                // Disable only this optional responder; the original
                // authenticated control and final TLS validation still run.
                Err(_)=>{enabled[slot]=false;continue;}
            };
            received+=1;
            let socket=self.sockets[slot].as_ref().unwrap();
            let data=if slot==0{&a[..n]}else{&b[..n]};
            for(p,proved)in socket.verified.iter().enumerate(){
                if !proved.is_some_and(|(addr,_)|addr==from){continue;}
                let key=probe_key(creds,&attempt,MATRIX_PAIR_KEY|p as u8);
                let parsed=stun_probe::parse(&key,3-self.role,data).map(|(kind,id)|(kind,id,true))
                    .or_else(||probe_parse(&key,&attempt,3-self.role,data).map(|(kind,id)|(kind,id,false)));
                let Some((kind,id,standard))=parsed else{continue;};
                if !matches!(kind,1|3){continue;}
                let wire=if standard{stun_probe::response(&key,kind+1,&id,from)?}
                    else{probe_frame(&key,&attempt,self.role,kind+1,&id)};
                // A non-blocking reply cannot delay an already ready relay
                // control message or consume the final QUIC Initial.
                let _=socket.socket.try_send_to(&wire,from);
                replies+=1;
                break;
            }
        }
    }
    pub(super) fn take(self, p: usize) -> ResultType<Proven> {
        if p >= PAIRS {
            bail!("invalid QUIC matrix pair");
        }
        let local = if self.role == 1 {
            p / MAX_SOCKETS
        } else {
            p % MAX_SOCKETS
        };
        let s = self
            .sockets
            .into_iter()
            .nth(local)
            .flatten()
            .ok_or_else(|| anyhow!("unverified QUIC matrix socket"))?;
        let (peer, rtt) = s.verified[p].ok_or_else(|| anyhow!("unverified QUIC matrix pair"))?;
        Ok(Proven {
            socket: s.socket,
            peer,
            rtt,
            slot: MATRIX_PAIR_KEY | p as u8,
            network: s.network,
        })
    }
}
pub(super) fn encode_ready(values: [u16; PAIRS]) -> [u8; PAIRS * 2] {
    let mut data = [0; PAIRS * 2];
    for (i, v) in values.iter().enumerate() {
        data[i * 2..i * 2 + 2].copy_from_slice(&v.to_be_bytes());
    }
    data
}
pub(super) fn decode_ready(data: &[u8]) -> ResultType<[u16; PAIRS]> {
    if data.len() != PAIRS * 2 {
        bail!("QUIC matrix READY shape");
    }
    Ok(std::array::from_fn(|i| {
        u16::from_be_bytes([data[2 * i], data[2 * i + 1]])
    }))
}
pub(super) fn choose(local: [u16; PAIRS], remote: [u16; PAIRS], relay: u64) -> Option<usize> {
    (0..PAIRS)
        .filter(|i| local[*i] > 0 && remote[*i] > 0)
        .filter(|i| {
            let direct = u64::from(local[*i].max(remote[*i]));
            relay < 25 || direct < 150 || direct <= relay.saturating_mul(3) / 2 + 50
        })
        .min_by_key(|i| (local[*i].max(remote[*i]), *i))
}

// One endpoint can prove its matching slot long before the peer's
// counterpart completes (asymmetric loss or scheduling). Keep the already
// proven socket answering authenticated checks until the other local slot
// settles, without issuing extra probes or extending the original deadline.
struct Settlement {
    expected:u8,
    state:tokio::sync::watch::Sender<u8>,
}
impl Settlement {
    fn new(count:usize)->Arc<Self> {
        let (state,_)=tokio::sync::watch::channel(0);
        Arc::new(Self{expected:(1u8<<count)-1,state})
    }
    fn slot(self:&Arc<Self>,id:usize)->SlotSettlement{
        SlotSettlement{shared:self.clone(),changes:self.state.subscribe(),bit:1u8<<id,settled:false}
    }
}
struct SlotSettlement {
    shared:Arc<Settlement>,
    changes:tokio::sync::watch::Receiver<u8>,
    bit:u8,
    settled:bool,
}
impl SlotSettlement {
    fn mark(&mut self){
        if !self.settled {
            self.settled=true;
            self.shared.state.send_modify(|mask|*mask|=self.bit);
        }
    }
    async fn wait_all(&mut self) {
        loop {
            if *self.changes.borrow_and_update()&self.shared.expected==self.shared.expected{return;}
            if self.changes.changed().await.is_err(){return;}
        }
    }
}
impl Drop for SlotSettlement {fn drop(&mut self){self.mark();}}
#[cfg(test)]
async fn prove_socket(
    local:CandidateSocket,remote:&Description,creds:&Credentials,role:u8,slot:usize,fixture:bool,
)->ResultType<SocketProof>{
    prove_socket_cooperative(local,remote,creds,role,slot,fixture,None,false).await
}
async fn prove_socket_cooperative(
    local: CandidateSocket,
    remote: &Description,
    creds: &Credentials,
    role: u8,
    slot: usize,
    fixture: bool,
    mut progress:Option<SlotSettlement>,
    triggered_enabled:bool,
) -> ResultType<SocketProof> {
    let CandidateSocket {
        socket, network, ..
    } = local;
    if !network.current().await {
        return Err(NetworkChanged.into());
    }
    let bound = socket.local_addr()?;
    if !bound.is_ipv4()
        || bound.ip().is_unspecified()
        || bound.port() == 0
        || fixture != bound.ip().is_loopback()
    {
        bail!("invalid matrix bound socket");
    }
    let mut states = Vec::new();
    for group in [slot, 1 - slot] {
        for addr in remote
            .addresses
            .iter()
            .filter(|x| x.slot as usize == group)
            .take(MAX_CANDIDATES)
        {
            address(addr.addr, fixture)?;
            states.push(PeerPath {
                group,
                proof: PathState::new(addr.addr),
                checks: 0,
                triggered_once:false,
                provisional_ip:None,
            });
        }
    }
    if states.is_empty() {
        bail!("no matrix candidates");
    }
    let keys: [mac::Key; MAX_SOCKETS] = std::array::from_fn(|group| {
        probe_key(
            creds,
            &remote.attempt,
            MATRIX_PAIR_KEY | pair(role, slot, group) as u8,
        )
    });
    let deadline = Instant::now() + Duration::from_millis(if fixture { 1300 } else { 2800 });
    let seed =
        attempt_pacing_seed(&remote.attempt) ^ (u64::from(role) << 8) ^ slot as u64;
    let mut next = Instant::now();
    let mut sends = 0;
    let mut received = 0;
    let mut icmp_errors=0u8;
    // Try the other socket before exhausting the matching socket's
    // alternate mappings. Preserve the first choice and per-path probes.
    if let Some(i)=states.iter().position(|s|s.group!=states[0].group){
        states[1..=i].rotate_right(1);
    }
    let mut cursor = 1;
    let mut learned = [false; MAX_SOCKETS];
    // Keep the previous same-IP correction quota independent of the
    // one-per-group provisional multi-egress correction.
    let mut learned_ip=[false;MAX_SOCKETS];
    let egress_diverse:[bool;MAX_SOCKETS]=std::array::from_fn(|g|triggered_enabled&&multiple_egress_ips(remote,g));
    let mut provisional_ip_count=0u32;
    let mut outstanding: Vec<(Id, usize, SocketAddr, Instant, u8, bool)> = vec![];
    let mut stun_sent = 0;
    let mut stun_verified = 0;
    let mut done_at = None;
    let mut settled=false;
    let mut late_answers=0u32;
    let mut triggered_checks=0u32;
    let mut preferred = None;
    let mut buf = [0u8; PROBE_MTU + 1];
    loop {
        let end = if settled{deadline}else{done_at.unwrap_or(deadline)};
        tokio::select! {biased;
            _=tokio::time::sleep_until(deadline)=>break,
            _=tokio::time::sleep_until(end),if !settled&&done_at.is_some()=>{
                settled=true;
                if let Some(p)=progress.as_mut(){p.mark();}else{break;}
            },
            _=async{if let Some(p)=progress.as_mut(){p.wait_all().await;}},if settled=>break,
            _=tokio::time::sleep_until(next),if sends<32&&!settled=>{
                // First two checks retain matching-slot priority. Thereafter
                // every real candidate shares the same global 32-send budget.
                let i=preferred.take().unwrap_or_else(||{
                    if sends<2 {return 0;} let i=cursor%states.len();cursor+=1;i
                });
                let s=&mut states[i];let dest=s.proof.addr;let group=s.group;
                let kind=if s.proof.small()&&!s.proof.proved()&&s.proof.padded_tries<4{
                    s.proof.padded_tries+=1;3
                }else{1};
                // Alternate on each real path, without increasing its budget.
                // Standard STUN remains distinct from the final QUIC mTLS proof.
                let standard=s.checks%2==0;s.checks=s.checks.saturating_add(1);
                let n=if standard{stun_probe::tx()}else{fresh()};
                let wire=if standard{stun_probe::request(&keys[group],role,kind,&n)?}
                    else{probe_frame(&keys[group],&remote.attempt,role,kind,&n)};
                if !s.proof.small(){
                    if let Some(budget)=s.provisional_ip.as_mut(){
                        if kind!=1||!budget.reserve(wire.len(),false){
                            // No busy loop if a provisional path exhausted its
                            // challenge quota. Other signed candidates retain
                            // their ordinary round-robin opportunities.
                            next=Instant::now()+paced_interval(sends.max(1),seed,fixture);
                            continue;
                        }
                    }
                }
                if standard{stun_sent+=1;}
                outstanding.push((n,group,dest,Instant::now(),kind,standard));sends+=1;
                next=Instant::now()+paced_interval(sends,seed,fixture);
                let _=tokio::time::timeout_at(end,socket.send_to(&wire,dest)).await;
            },
            r=socket.recv_from(&mut buf)=>{
                let(n,from)=match r{Ok(v)=>v,Err(e) if retryable_candidate_icmp(&e,&mut icmp_errors)=>continue,Err(e)=>return Err(e.into())};
                received+=1;if received>128{bail!("QUIC matrix receive budget");}
                if address(from,fixture).is_err(){continue;}
                // Source is either an advertised IP, a previously learned
                // exact source, or a small authenticated request from a
                // genuinely observed multi-egress peer. No response-only
                // learning, arbitrary destination guesses or new scanning.
                let packet_len=n;
                let mut parsed=None;
                for group in 0..MAX_SOCKETS{
                    let signed_ip=remote.addresses.iter().any(|a|a.slot as usize==group&&a.addr.ip()==from.ip());
                    let known=states.iter().any(|s|s.group==group&&s.proof.addr==from);
                    let can_learn_ip=!settled&&egress_diverse[group]&&!learned_ip[group];
                    if !signed_ip&&!known&&!can_learn_ip{continue;}
                    let decoded=stun_probe::parse(&keys[group],3-role,&buf[..n]).map(|(k,id)|(k,id,true))
                        .or_else(||probe_parse(&keys[group],&remote.attempt,3-role,&buf[..n]).map(|(k,id)|(k,id,false)));
                    if let Some((kind,id,standard))=decoded{
                        if !signed_ip&&!known&&kind!=1{continue;}
                        parsed=Some((group,kind,id,standard,signed_ip));break;
                    }
                }
                let Some((group,kind,n,standard,signed_ip))=parsed else{continue;};
                let i=match states.iter().position(|s|s.group==group&&s.proof.addr==from){
                    Some(i)=>i,
                    None if signed_ip&&!learned[group]&&kind==1=>{
                        learned[group]=true;let i=states.len();
                        states.push(PeerPath{group,proof:PathState::new(from),checks:0,triggered_once:false,provisional_ip:None});
                        preferred=Some(i);i
                    },
                    None if !signed_ip&&!settled&&egress_diverse[group]&&!learned_ip[group]&&kind==1=>{
                        learned_ip[group]=true;provisional_ip_count+=1;let i=states.len();
                        states.push(PeerPath{group,proof:PathState::new(from),checks:0,triggered_once:false,provisional_ip:Some(ProvisionalIp::default())});
                        preferred=Some(i);i
                    },
                    None=>continue,
                };
                let entry=&mut states[i];
                if !entry.proof.small(){
                    if let Some(budget)=entry.provisional_ip.as_mut(){
                        // An unproved source may not trigger a padded response
                        // or contribute an unsolicited padded proof.
                        if !matches!(kind,1|2){continue;}
                        budget.receive(packet_len);
                    }
                }
                // An authenticated inbound check is direct evidence that
                // this exact signed/corrected pair is worth testing now.
                // Promote it once only, at the existing paced send tick;
                // repeated peer packets cannot starve the remaining pairs
                // or increase the 32-send limit.
                if triggered_enabled&&!settled&&kind==1&&!entry.triggered_once&&entry.proof.rtt.is_none(){
                    entry.triggered_once=true;
                    preferred=Some(i);
                    triggered_checks=triggered_checks.saturating_add(1);
                }
                let s=&mut entry.proof;
                if matches!(kind,1|3){
                    if kind==1{s.seen=true;}else{s.padded_seen=true;}
                    let wire=if standard{stun_probe::response(&keys[group],kind+1,&n,from)?}
                        else{probe_frame(&keys[group],&remote.attempt,role,kind+1,&n)};
                    if !s.small(){
                        if let Some(budget)=entry.provisional_ip.as_mut(){
                            if kind!=1||!budget.reserve(wire.len(),true){continue;}
                        }
                    }
                    if settled{late_answers=late_answers.saturating_add(1);}
                    let _=tokio::time::timeout_at(end,socket.send_to(&wire,from)).await;
                }else if let Some(j)=outstanding.iter().position(|(c,g,d,_,k,fmt)|*c==n&&*g==group&&*d==from&&*k+1==kind&&*fmt==standard){
                    if standard{stun_verified+=1;}
                    let(_,_,_,sent,k,_)=outstanding.swap_remove(j);let elapsed=sent.elapsed();
                    let x=if k==1{&mut s.rtt}else{&mut s.padded_rtt};*x=Some(x.map_or(elapsed,|old|old.min(elapsed)));
                }
                if s.small()&&!s.proved()&&s.padded_tries<4{preferred=Some(i);}
                // A matching path gets the old fast settle window; otherwise
                // keep validating cross-pairs until the shared deadline.
                if group==slot&&s.proved()&&done_at.is_none(){
                    done_at=Some(deadline.min(Instant::now()+Duration::from_millis(if fixture{180}else{250})));
                }
            }
        }
    }
    let mut verified = [None; PAIRS];
    let mut verified_new_ip=0u32;
    for s in states {
        let p = pair(role, slot, s.group);
        let a = s.proof;
        if !a.proved() {
            continue;
        }
        if s.provisional_ip.is_some(){verified_new_ip+=1;}
        let r = a.rtt.unwrap().max(a.padded_rtt.unwrap());
        if verified[p].is_none_or(|(_, old)| r < old) {
            verified[p] = Some((a.addr, r));
        }
    }
    if !network.current().await {
        return Err(NetworkChanged.into());
    }
    if !fixture {
        hbb_common::log::info!(
             "ZZLink QUIC matrix: local_slot={} probes={} received={} proved_pairs={} stun_sent={} stun_verified={} late_authenticated_answers={} triggered_checks={} candidate_icmp={} provisional_multiegress={} verified_multiegress={}",
            slot,
            sends,
            received,
            verified.iter().flatten().count(),stun_sent,stun_verified,late_answers,triggered_checks,icmp_errors,provisional_ip_count,verified_new_ip
        );
    }
    Ok(SocketProof {
        socket,
        network,
        verified,
    })
}
pub(super) async fn prove(
    slots: Vec<CandidateSocket>,
    remote: &Description,
    creds: &Credentials,
    role: u8,
    fixture: bool,
) -> ResultType<CandidateMatrix> {
    let pin = slots.first().map(|s| s.network.clone());
    if slots.is_empty()||slots.len()>MAX_SOCKETS{bail!("invalid QUIC matrix slot count");}
    let settlement=Settlement::new(slots.len());
    let mut slots = slots.into_iter();
    async fn one(
        slot: Option<CandidateSocket>,
        remote: &Description,
        creds: &Credentials,
        role: u8,
        id: usize,
        fixture: bool,
        settlement:&Arc<Settlement>,
    ) -> Option<SocketProof> {
        prove_socket_cooperative(slot?, remote, creds, role, id, fixture,Some(settlement.slot(id)),true)
            .await
            .ok()
    }
    let (a, b) = tokio::join!(
        one(slots.next(), remote, creds, role, 0, fixture,&settlement),
        one(slots.next(), remote, creds, role, 1, fixture,&settlement)
    );
    if let Some(pin) = pin {
        if !pin.current().await {
            return Err(NetworkChanged.into());
        }
    }
    Ok(CandidateMatrix {
        sockets: [a, b],
        role,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    async fn filtered_peer(standard: bool, drop_large: bool) -> ResultType<bool> {
        hbb_common::sodiumoxide::init().unwrap();
        let creds = Credentials {
            session: fresh(),
            secret: mac::gen_key(),
        };
        let attempt = fresh();
        let a = UdpSocket::bind("127.0.0.1:0").await?;
        let b = UdpSocket::bind("127.0.0.1:0").await?;
        let a_addr = a.local_addr()?;
        let b_addr = b.local_addr()?;
        let local = CandidateSocket {
            socket: a,
            addresses: vec![a_addr],
            network: NetworkPin::capture(true).await?,
        };
        let remote = Description {
            attempt,
            preparation_ms: 0,
            addresses: vec![CandidateAddress {
                slot: 0,
                addr: b_addr,
            }],
            cert: Identity::new()?.cert,
        };
        let key = probe_key(&creds, &attempt, MATRIX_PAIR_KEY);
        // Real loopback peer discards the other wire format entirely and may
        // also discard every datagram large enough for QUIC.
        let worker = tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(25));
            let mut buf = [0u8; PROBE_MTU + 1];
            let mut large = false;
            loop {
                tokio::select! {
                    _=tick.tick()=>{
                        let kind=if large && !drop_large{3}else{1};
                        let n=if standard{stun_probe::tx()}else{fresh()};
                        let wire=if standard{stun_probe::request(&key,2,kind,&n).unwrap()}else{probe_frame(&key,&attempt,2,kind,&n)};
                        let _=b.send_to(&wire,a_addr).await;
                    },
                    r=b.recv_from(&mut buf)=>{
                        let Ok((n,from))=r else{break;};if from!=a_addr||drop_large&&n>=PROBE_MTU{continue;}
                        let parsed=if standard{stun_probe::parse(&key,1,&buf[..n])}else{probe_parse(&key,&attempt,1,&buf[..n])};
                        let Some((kind,id))=parsed else{continue;};
                        if matches!(kind,1|3){
                            if kind==3{large=true;}
                            let wire=if standard{stun_probe::response(&key,kind+1,&id,from).unwrap()}else{probe_frame(&key,&attempt,2,kind+1,&id)};
                            let _=b.send_to(&wire,from).await;
                        }
                    }
                }
            }
        });
        let result = prove_socket(local, &remote, &creds, 1, 0, true).await;
        worker.abort();
        Ok(result?.verified[0].is_some())
    }

    // Same two local UDP sockets and signed peer, with a late authenticated
    // padded request on the proven socket while the sibling is blackholed.
    // Baseline uses the original local early-exit policy; the cooperative
    // branch uses the exact production matrix function.
    async fn late_peer_trial(cooperative:bool,control_wait:bool)->ResultType<(bool,bool)>{
        hbb_common::sodiumoxide::init().unwrap();
        let creds=Credentials{session:fresh(),secret:mac::gen_key()};
        let attempt=fresh();
        let a=UdpSocket::bind("127.0.0.1:0").await?;
        let a2=UdpSocket::bind("127.0.0.1:0").await?;
        let b=UdpSocket::bind("127.0.0.1:0").await?;
        let a_addr=a.local_addr()?;
        let a2_addr=a2.local_addr()?;
        let b_addr=b.local_addr()?;
        let network=NetworkPin::capture(true).await?;
        let slot0=CandidateSocket{socket:a,addresses:vec![a_addr],network:network.clone()};
        let slot1=CandidateSocket{socket:a2,addresses:vec![a2_addr],network};
        let remote=Description{attempt,preparation_ms:0,
            addresses:vec![CandidateAddress{slot:0,addr:b_addr}],cert:Identity::new()?.cert};
        let key=probe_key(&creds,&attempt,MATRIX_PAIR_KEY);
        let worker=tokio::spawn(async move {
            let start=Instant::now();
            let mut tick=tokio::time::interval(Duration::from_millis(25));
            let late=fresh();
            let mut late_sent=false;
            let mut large=false;
            let mut buf=[0;PROBE_MTU+1];
            loop {
                tokio::select!{
                    _=tokio::time::sleep_until(start+Duration::from_millis(1150))=>return false,
                    _=tokio::time::sleep_until(start+Duration::from_millis(800)),if !late_sent=>{
                        late_sent=true;
                        b.send_to(&probe_frame(&key,&attempt,2,3,&late),a_addr).await.unwrap();
                    },
                    _=tick.tick(),if start.elapsed()<Duration::from_millis(300)=>{
                        let kind=if large{3}else{1};
                        b.send_to(&probe_frame(&key,&attempt,2,kind,&fresh()),a_addr).await.unwrap();
                    },
                    r=b.recv_from(&mut buf)=>{
                        let Ok((n,from))=r else{return false;};
                        if from!=a_addr{continue;}
                        if let Some((kind,id))=probe_parse(&key,&attempt,1,&buf[..n]){
                            if kind==4&&id==late&&late_sent{return true;}
                            if matches!(kind,1|3){
                                if kind==3{large=true;}
                                b.send_to(&probe_frame(&key,&attempt,2,kind+1,&id),from).await.unwrap();
                            }
                        }
                    }
                }
            }
        });
        let proven=if control_wait{
            let matrix=prove(vec![slot0],&remote,&creds,1,true).await?;
            let control=async{tokio::time::sleep(Duration::from_millis(1000)).await;Ok(())};
            if cooperative{matrix.wait_for_control(&creds,attempt,control).await?;}
            else{control.await?;}
            matrix.samples()[0]>0
        }else if cooperative{
            let matrix=prove(vec![slot0,slot1],&remote,&creds,1,true).await?;
            matrix.samples()[0]>0
        }else{
            let (first,_)=tokio::join!(prove_socket(slot0,&remote,&creds,1,0,true),
                prove_socket(slot1,&remote,&creds,1,1,true));
            first?.verified[0].is_some()
        };
        Ok((proven,worker.await?))
    }
    #[tokio::test]
    async fn cooperative_matrix_answers_late_authenticated_peer_without_extra_deadline() {
        let (old_proven,old_reply)=late_peer_trial(false,false).await.unwrap();
        let (new_proven,new_reply)=late_peer_trial(true,false).await.unwrap();
        assert!(old_proven&&new_proven,"both original and new matching path have real proofs");
        assert!(!old_reply&&new_reply,"only cooperative socket answers delayed authenticated padded check");
    }

    #[tokio::test]
    async fn nominated_control_wait_preserves_proven_socket_late_authenticated_response(){
        let(old_proven,old_reply)=late_peer_trial(false,true).await.unwrap();
        let(new_proven,new_reply)=late_peer_trial(true,true).await.unwrap();
        assert!(old_proven&&new_proven);
        assert!(!old_reply&&new_reply,"only live responder during authenticated control wait replies");
    }
    // The peer has a short authenticated reciprocal-reachability window.
    // Three earlier signed addresses are blackholed; only the fourth is real.
    // The exact same packet budget and candidate list is used in both trials.
    async fn triggered_window_trial(triggered:bool)->ResultType<bool>{
        hbb_common::sodiumoxide::init().unwrap();
        let creds=Credentials{session:fresh(),secret:mac::gen_key()};
        let attempt=fresh();
        let a=UdpSocket::bind("127.0.0.1:0").await?;
        let b=UdpSocket::bind("127.0.0.1:0").await?;
        let dead1=UdpSocket::bind("127.0.0.1:0").await?;
        let dead2=UdpSocket::bind("127.0.0.1:0").await?;
        let dead3=UdpSocket::bind("127.0.0.1:0").await?;
        let a_addr=a.local_addr()?;
        let b_addr=b.local_addr()?;
        let first=dead1.local_addr()?;
        // Real closed UDP port: on Windows it may generate an ICMP which
        // must not terminate this shared socket's other candidates.
        drop(dead1);
        let addresses=[first,dead2.local_addr()?,dead3.local_addr()?,b_addr]
            .into_iter().map(|addr|CandidateAddress{slot:0,addr}).collect();
        let local=CandidateSocket{socket:a,addresses:vec![a_addr],network:NetworkPin::capture(true).await?};
        let remote=Description{attempt,preparation_ms:0,addresses,cert:Identity::new()?.cert};
        let k=probe_key(&creds,&attempt,MATRIX_PAIR_KEY);
        let worker=tokio::spawn(async move{
            let started=Instant::now();
            let end=started+Duration::from_millis(150);
            let mut ticker=tokio::time::interval(Duration::from_millis(15));
            let mut buf=[0;PROBE_MTU+1];
            let mut padded=false;
            loop {
                tokio::select!{biased;
                    _=tokio::time::sleep_until(end)=>break,
                    _=ticker.tick()=>{
                        let kind=if padded{3}else{1};
                        b.send_to(&probe_frame(&k,&attempt,2,kind,&fresh()),a_addr).await.unwrap();
                    },
                    r=b.recv_from(&mut buf)=>{
                        let Ok((n,from))=r else{break;};
                        if from!=a_addr{continue;}
                        if let Some((kind,id))=stun_probe::parse(&k,1,&buf[..n]){
                            if matches!(kind,1|3){
                                if kind==3{padded=true;}
                                b.send_to(&stun_probe::response(&k,kind+1,&id,from).unwrap(),from).await.unwrap();
                            }
                        }else if let Some((kind,id))=probe_parse(&k,&attempt,1,&buf[..n]){
                            if matches!(kind,1|3){
                                if kind==3{padded=true;}
                                b.send_to(&probe_frame(&k,&attempt,2,kind+1,&id),from).await.unwrap();
                            }
                        }
                    }
                }
            }
            // Keep the port bound after the simulated reachability window.
            // Ignore traffic rather than treating port closure as the
            // cause of the failed baseline path.
            tokio::time::sleep_until(started+Duration::from_millis(1400)).await;
            drop(b);
        });
        let result=prove_socket_cooperative(local,&remote,&creds,1,0,true,None,triggered).await?;
        worker.await?;
        Ok(result.verified[0].is_some())
    }
    #[tokio::test]
    async fn triggered_authenticated_path_can_win_short_reciprocal_window() {
        let old=triggered_window_trial(false).await.unwrap();
        let new=triggered_window_trial(true).await.unwrap();
        assert!(!old&&new,"triggered scheduling must find the real path inside the same finite window");
    }
    #[test]
    fn provisional_source_budget_requires_input_and_limits_preproof_amplification(){
        let mut b=ProvisionalIp::default();
        assert!(!b.reserve(80,false));
        b.receive(80);
        assert!(b.reserve(80,true));
        assert!(b.reserve(80,false));
        assert!(b.reserve(80,false));
        assert!(!b.reserve(1,false));
        assert!(!b.reserve(1,true));
        b.receive(80);
        assert!(b.reserve(80,true));
        assert!(!b.reserve(1,true));
    }
    async fn multiegress_trial(enabled:bool,diverse:bool,authenticated:bool)->ResultType<bool>{
        hbb_common::sodiumoxide::init().unwrap();
        let creds=Credentials{session:fresh(),secret:mac::gen_key()};
        let attempt=fresh();
        let a=UdpSocket::bind("127.0.0.1:0").await?;
        let b=UdpSocket::bind("127.0.0.3:0").await?;
        let dead1=UdpSocket::bind("127.0.0.1:0").await?;
        let dead2=UdpSocket::bind(if diverse{"127.0.0.2:0"}else{"127.0.0.1:0"}).await?;
        let a_addr=a.local_addr()?;
        let b_addr=b.local_addr()?;
        let remote=Description{attempt,preparation_ms:0,addresses:vec![
            CandidateAddress{slot:0,addr:dead1.local_addr()?},
            CandidateAddress{slot:0,addr:dead2.local_addr()?}],cert:Identity::new()?.cert};
        let local=CandidateSocket{socket:a,addresses:vec![a_addr],network:NetworkPin::capture(true).await?};
        let mut key=probe_key(&creds,&attempt,MATRIX_PAIR_KEY);
        if !authenticated{key.0[0]^=1;}
        let worker=tokio::spawn(async move{
            let until=Instant::now()+Duration::from_millis(1200);
            let mut tick=tokio::time::interval(Duration::from_millis(40));
            let mut padded=false;
            let mut buf=[0;PROBE_MTU+1];
            loop{
                tokio::select!{biased;
                    _=tokio::time::sleep_until(until)=>break,
                    _=tick.tick()=>{
                        let kind=if padded{3}else{1};
                        let wire=probe_frame(&key,&attempt,2,kind,&fresh());
                        let _=b.send_to(&wire,a_addr).await;
                    },
                    r=b.recv_from(&mut buf)=>{
                        let Ok((n,from))=r else{break;};
                        if from!=a_addr{continue;}
                        if let Some((kind,id))=stun_probe::parse(&key,1,&buf[..n]){
                            if matches!(kind,1|3){
                                if kind==3{padded=true;}
                                b.send_to(&stun_probe::response(&key,kind+1,&id,from).unwrap(),from).await.unwrap();
                            }
                        }else if let Some((kind,id))=probe_parse(&key,&attempt,1,&buf[..n]){
                            if matches!(kind,1|3){
                                if kind==3{padded=true;}
                                b.send_to(&probe_frame(&key,&attempt,2,kind+1,&id),from).await.unwrap();
                            }
                        }
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
            drop(b);
        });
        let proof=prove_socket_cooperative(local,&remote,&creds,1,0,true,None,enabled).await?;
        worker.abort();
        Ok(proof.verified[0].is_some_and(|(addr,_)|addr==b_addr))
    }
    #[tokio::test]
    async fn multiegress_authenticated_source_requires_observed_diversity_and_two_way_proof(){
        assert!(!multiegress_trial(false,true,true).await.unwrap(),"old policy rejects unadvertised IP");
        assert!(multiegress_trial(true,true,true).await.unwrap(),"fresh source is proved in both sizes");
        assert!(!multiegress_trial(true,false,true).await.unwrap(),"single-egress remains strict");
        assert!(!multiegress_trial(true,true,false).await.unwrap(),"wrong MAC never learns source");
    }
    #[tokio::test]
    async fn peer_filter_accepts_only_one_wire_format_without_false_direct() {
        assert!(filtered_peer(true, false).await.unwrap());
        assert!(filtered_peer(false, false).await.unwrap());
        assert!(!filtered_peer(true, true).await.unwrap());
    }
}
