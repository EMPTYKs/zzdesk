//! Optional application-flow hook for an already authenticated logical TCP
//! facade. This crate does not know application protobufs or ZZDesk's owner
//! policy. Only the root application may install an authorized adapter.
//! Normal TCP/proxy/KCP/WebSocket/WebRTC constructors remain unmodified.
use super::TcpStreamTrait;
use crate::{ResultType,bytes::BytesMut};
use std::{future::Future,io,pin::Pin,sync::Arc,task::{Context,Poll}};
use tokio::{io::{AsyncRead,AsyncWrite,ReadBuf},sync::Mutex};

pub type AppFlowFuture<'a,T>=Pin<Box<dyn Future<Output=T>+Send+'a>>;
pub type AppFlowRead=Option<Result<BytesMut,io::Error>>;

/// Distinguish a typed protobuf call from an arbitrary raw send. The root
/// adapter must not infer a data class from arbitrary byte streams.
pub enum AppFlowOutbound{Typed(Vec<u8>),Raw(Vec<u8>)}
pub enum AppFlowSend{
    /// The adapter owns the exact message (held or scheduled). No old-path
    /// bytes are written. Queue rejection cannot report successful admission.
    Accepted,
    /// Explicitly designate this as an old-path message (before gate or
    /// authenticated owner-control only after activation).
    Legacy(Vec<u8>),
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum AppFlowDelivery{Legacy,Flow}

/// Implemented by the application, not hbb_common. All receive operations must
/// be cancellation-safe: existing select! loops cancel pending reads. Never
/// consume a logical delivery then await something else before returning it.
/// send must not wait for an ACK or activation control that only the caller's
/// blocked application loop can process. Private physical actor may process
/// transport ACKs concurrently. Admission failure must revoke/wake the owner
/// rather than silently discard a reliable message.
pub trait AppFlowTransport:Send+Sync+'static{
    fn send<'a>(&'a mut self,message:AppFlowOutbound)->AppFlowFuture<'a,ResultType<AppFlowSend>>;
    fn receive<'a>(&'a mut self)->AppFlowFuture<'a,AppFlowRead>;
    /// Validate old encrypted frames before delivering while this adapter is
    /// installed; post-drain app data must fail closed. Internal authenticated
    /// owner/activation controls may remain on the existing ordered stream.
    fn legacy_received(&mut self,bytes:&[u8])->ResultType<()>;
    fn legacy_sent(&mut self,_success:bool)->ResultType<()>{Ok(())}
    fn can_detach(&self)->bool{false}
    /// Called after the old application handler actually consumed the
    /// returned frame. Legacy owner controls are excluded from drain counts
    /// by the root adapter (which tracks its last delivered old frame).
    fn accepted<'a>(&'a mut self,origin:AppFlowDelivery)->AppFlowFuture<'a,ResultType<()>>;
    /// Latch a terminal owner state and wake the physical/app reader.
    fn revoke(&mut self);
}
pub type AppFlowHandle=Arc<Mutex<Box<dyn AppFlowTransport>>>;

/// Only wraps the existing virtual AppPipe when the feature is available.
/// Adding this wrapper does not enable v4 or change bytes/read/write behavior.
/// The optional adapter is cloned out before selecting both receive paths,
/// so no borrow of the inner Framed transport is held across the second read.
pub struct AppFlowIo{
    inner:Box<dyn TcpStreamTrait+Send+Sync>,
    handle:Option<AppFlowHandle>,
    delivery:Option<AppFlowDelivery>,invalid:bool,
}
impl AppFlowIo{
    pub fn new(io:impl TcpStreamTrait+Send+Sync+'static)->Self{
        Self{inner:Box::new(io),handle:None,delivery:None,invalid:false}
    }
    pub(super) fn install(&mut self,adapter:Box<dyn AppFlowTransport>)->ResultType<()>{
        if self.handle.is_some(){crate::bail!("application flow already installed");}
        self.handle=Some(Arc::new(Mutex::new(adapter)));Ok(())
    }
    pub(super) fn handle(&self)->Option<AppFlowHandle>{self.handle.clone()}
    pub(super) fn detach(&mut self){self.handle=None;self.delivery=None;self.invalid=false;}
    pub(super) fn has_pending_delivery(&self)->bool{self.delivery.is_some()}
    pub(super) fn mark_delivery(&mut self,origin:AppFlowDelivery)->ResultType<()>{
        if self.delivery.is_some(){crate::bail!("application previous delivery not accepted");}
        self.delivery=Some(origin);Ok(())
    }
    pub(super) fn delivery(&self)->Option<AppFlowDelivery>{self.delivery}
    pub(super) fn clear_delivery(&mut self){self.delivery=None;}
    pub(super) fn invalid(&self)->bool{self.invalid}
    pub(super) fn invalidate(&mut self){self.invalid=true;if let Some(h)=self.handle.as_ref(){if let Ok(mut a)=h.try_lock(){a.revoke();}}}
}
impl AsyncRead for AppFlowIo{
    fn poll_read(mut self:Pin<&mut Self>,cx:&mut Context<'_>,buf:&mut ReadBuf<'_>)->Poll<io::Result<()>>{
        Pin::new(&mut *self.inner).poll_read(cx,buf)
    }
}
impl AsyncWrite for AppFlowIo{
    fn poll_write(mut self:Pin<&mut Self>,cx:&mut Context<'_>,buf:&[u8])->Poll<io::Result<usize>>{
        Pin::new(&mut *self.inner).poll_write(cx,buf)
    }
    fn poll_flush(mut self:Pin<&mut Self>,cx:&mut Context<'_>)->Poll<io::Result<()>>{
        Pin::new(&mut *self.inner).poll_flush(cx)
    }
    fn poll_shutdown(mut self:Pin<&mut Self>,cx:&mut Context<'_>)->Poll<io::Result<()>>{
        Pin::new(&mut *self.inner).poll_shutdown(cx)
    }
}
