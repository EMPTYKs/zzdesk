// A new *known* network can make a previously failed direct path possible.
// A bounded stable observation only advances an already scheduled retry;
// never adds an attempt, authorizes an owner or changes a selected route.
use std::time::Duration;
const STABLE:Duration=Duration::from_secs(3);
// A delayed observer must not infer uninterrupted stability.
const MAX_OBSERVATION_GAP:Duration=Duration::from_secs(2);
const HOST_GUARD:Duration=Duration::from_secs(25);
pub(super) struct EpochWake<E>{
    baseline:E,
    changed:Option<(E,Duration,Duration)>,
    fired:bool,
}
impl<E:Clone+Eq> EpochWake<E>{
    pub(super) fn new(baseline:E)->Self{
        Self{baseline,changed:None,fired:false}
    }
    pub(super) fn observe(&mut self,epoch:Option<E>,wait_age:Duration,cycle_age:Duration)->bool{
        if self.fired{return false;}
        let Some(epoch)=epoch else{self.changed=None;return false;};
        if epoch==self.baseline{self.changed=None;return false;}
        if !self.changed.as_ref().is_some_and(|(prior,_,last)|
            prior==&epoch&&wait_age>=*last&&wait_age.saturating_sub(*last)<=MAX_OBSERVATION_GAP){
            self.changed=Some((epoch,wait_age,wait_age));
            return false;
        }
        let (_,since,last)=self.changed.as_mut().unwrap();
        *last=wait_age;
        let since=*since;
        if wait_age.saturating_sub(since)>=STABLE&&cycle_age>=HOST_GUARD{
            self.fired=true;return true;
        }
        false
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    fn sec(v:u64)->Duration{Duration::from_secs(v)}
    #[test]
    fn stable_known_network_switch_wakes_one_already_due_cycle(){
        let mut gate=EpochWake::new(1);
        for age in 0..4{
            assert_eq!(gate.observe(Some(2),sec(age),sec(40+age)),age==3);
        }
        for age in 4..20{assert!(!gate.observe(Some(2),sec(age),sec(40+age)));}
    }
    #[test]
    fn unknown_flapping_and_return_to_baseline_cannot_advance_retry(){
        let mut gate=EpochWake::new(1);
        let seq=[Some(2),Some(2),None,Some(2),Some(3),Some(3),Some(1),Some(3),None,Some(3),Some(3),Some(3),Some(3)];
        for (age,ep) in seq.into_iter().enumerate(){
            assert_eq!(gate.observe(ep,sec(age as u64),sec(60+age as u64)),age==12);
        }
    }
    #[test]
    fn host_minimum_guard_is_never_bypassed(){
        let mut gate=EpochWake::new(1);
        for age in 0..=10{
            assert_eq!(gate.observe(Some(2),sec(age),sec(15+age)),age==10);
        }
    }
    #[test]
    fn no_network_change_preserves_all_scheduled_waiting(){
        let mut gate=EpochWake::new(1);
        for age in 0..=65{
            assert!(!gate.observe(Some(1),sec(age),sec(45+age)));
        }
    }
    #[test]
    fn scheduler_pause_does_not_fabricate_three_seconds_of_observations(){
        let mut gate=EpochWake::new(1);
        assert!(!gate.observe(Some(2),sec(1),sec(51)));
        assert!(!gate.observe(Some(2),sec(5),sec(55)));
        assert!(!gate.observe(Some(2),sec(6),sec(56)));
        assert!(!gate.observe(Some(2),sec(7),sec(57)));
        assert!(gate.observe(Some(2),sec(8),sec(58)));
    }
    #[test]
    fn stable_switch_saves_wait_without_increasing_attempt_budget(){
        let mut gate=EpochWake::new(1);
        let baseline_delay=sec(60);
        let mut wake=None;
        for age in 0..=60{
            let ep=if age<10{1}else{2};
            if gate.observe(Some(ep),sec(age),sec(40+age)){wake=Some(sec(age));break;}
        }
        assert_eq!(wake,Some(sec(13)));
        assert_eq!(baseline_delay-wake.unwrap(),sec(47));
    }
}

