//! Opt-in gaming target evidence. The ordinary QoS path stays unchanged.
use std::collections::VecDeque;
use std::time::{Duration,Instant};
const MAX_SAMPLES:usize=24;
const MIN_SAMPLES:usize=12;
const FRESH:Duration=Duration::from_secs(2);

#[derive(Clone,Debug,Default)]
pub(crate) struct CaptureBudget {
    display_hz:u16,
    low_latency_hardware:bool,
    samples:VecDeque<(Instant,u64)>,
}
impl CaptureBudget {
    pub(crate) fn sample(&mut self,display_hz:u16,hardware:bool,processing:Duration,now:Instant){
        if self.display_hz!=display_hz || self.low_latency_hardware!=hardware {
            self.samples.clear();
        }
        self.display_hz=display_hz;
        self.low_latency_hardware=hardware;
        if !hardware || display_hz<59 {
            self.samples.clear();return;
        }
        while self.samples.front().is_some_and(|(at,_)|now.saturating_duration_since(*at)>FRESH){
            self.samples.pop_front();
        }
        if self.samples.len()>=MAX_SAMPLES{self.samples.pop_front();}
        self.samples.push_back((now,processing.as_micros().min(u64::MAX as u128) as u64));
    }
    pub(crate) fn cap(&self,now:Instant)->u32{
        if !self.low_latency_hardware || self.display_hz<59{return 30;}
        let mut recent:Vec<_>=self.samples.iter()
            .filter(|(at,_)|now.saturating_duration_since(*at)<=FRESH)
            .map(|(_,us)|*us).collect();
        if recent.len()<MIN_SAMPLES{return 30;}
        recent.sort_unstable();
        // Conservative p90 host capture+encode budget, not an achieved FPS claim.
        let p90=recent[(recent.len()*9-1)/10];
        if self.display_hz>=119 && p90<=6_000 {120}
        else if p90<=12_000 {60}
        else {30}
    }
}
pub(crate) fn negotiated_cap(host:u32,decoder:u32,direct:bool,ordinary:u32)->u32{
    let fallback=ordinary.clamp(1,30).min(if decoder==0{30}else{decoder.clamp(1,120)});
    if !direct{return fallback;}
    let limit=host.min(decoder).min(120);
    if limit>=120{120}else if limit>=60{60}else{fallback}
}
#[cfg(windows)]
pub(crate) fn windows_display_hz(name:&str)->u16{
    use winapi::um::{wingdi::DEVMODEW,winuser::{EnumDisplaySettingsExW,ENUM_CURRENT_SETTINGS}};
    let name=name.trim_end_matches('\0');
    if name.is_empty(){return 0;}
    let wide:Vec<u16>=name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut mode:DEVMODEW=unsafe{std::mem::zeroed()};
    mode.dmSize=std::mem::size_of::<DEVMODEW>() as u16;
    if unsafe{EnumDisplaySettingsExW(wide.as_ptr(),ENUM_CURRENT_SETTINGS,&mut mode,0)}==0{return 0;}
    u16::try_from(mode.dmDisplayFrequency).unwrap_or(0)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test] fn cap_requires_current_measured_pipeline_and_display(){
        let t=Instant::now();
        let mut b=CaptureBudget::default();
        for _ in 0..11{b.sample(144,true,Duration::from_millis(4),t);}
        assert_eq!(b.cap(t),30);
        b.sample(144,true,Duration::from_millis(4),t);
        assert_eq!(b.cap(t),120);
        for _ in 0..12{b.sample(144,true,Duration::from_millis(10),t);}
        assert_eq!(b.cap(t),60);
        assert_eq!(b.cap(t+Duration::from_secs(3)),30);
        b.sample(144,false,Duration::from_millis(1),t);
        assert_eq!(b.cap(t),30);
        for _ in 0..12{b.sample(60,true,Duration::from_millis(4),t);}
        assert_eq!(b.cap(t),60);
    }
    #[test] fn negotiated_ceiling_never_exceeds_measured_or_public_relay_fallback(){
        assert_eq!(negotiated_cap(120,120,true,30),120);
        assert_eq!(negotiated_cap(120,90,true,30),60);
        assert_eq!(negotiated_cap(60,120,true,30),60);
        assert_eq!(negotiated_cap(120,120,false,30),30);
        assert_eq!(negotiated_cap(30,20,true,25),20);
        assert_eq!(negotiated_cap(120,0,true,15),15);
    }
}