//! Optional owner/4 five-class physical QUIC binding, separate from the
//! original owner/2 primary and owner/3 bridge-control streams. A caller
//! must establish the existing verified owner candidate and ALPN first;
//! these physical streams never authorize or activate application traffic.
use super::*;
const LABEL:&[u8]=b"EXPORTER-ZZLink-QUIC-AppFlow-v4";
pub(in crate::zzlink) const CLASS_COUNT:usize=5;
pub(in crate::zzlink) type AppFlowLanes=[FramedStream;CLASS_COUNT];

struct ClassIo{tx:quinn::SendStream,rx:quinn::RecvStream}
impl AsyncRead for ClassIo{
    fn poll_read(mut self:Pin<&mut Self>,cx:&mut Context<'_>,buf:&mut ReadBuf<'_>)->Poll<io::Result<()>>{
        AsyncRead::poll_read(Pin::new(&mut self.rx),cx,buf)
    }
}
impl AsyncWrite for ClassIo{
    fn poll_write(mut self:Pin<&mut Self>,cx:&mut Context<'_>,buf:&[u8])->Poll<io::Result<usize>>{
        AsyncWrite::poll_write(Pin::new(&mut self.tx),cx,buf)
    }
    fn poll_flush(mut self:Pin<&mut Self>,cx:&mut Context<'_>)->Poll<io::Result<()>>{
        AsyncWrite::poll_flush(Pin::new(&mut self.tx),cx)
    }
    fn poll_shutdown(mut self:Pin<&mut Self>,cx:&mut Context<'_>)->Poll<io::Result<()>>{
        AsyncWrite::poll_shutdown(Pin::new(&mut self.tx),cx)
    }
}
fn class_priority(i:usize)->i32{[32,24,8,16,0][i]}
fn class_binding(conn:&Connection,session:Id,attempt:Id,primary:Id,class:usize)->ResultType<(Id,secretbox::Key)>{
    let mut context=Vec::with_capacity(97);context.extend_from_slice(&session);context.extend_from_slice(&attempt);
    context.extend_from_slice(&primary);context.push(u8::try_from(class)?);
    let mut bytes=[0u8;64];
    conn.export_keying_material(&mut bytes,LABEL,&context).map_err(|_|anyhow!("QUIC appflow class exporter"))?;
    let transcript:Id=bytes[..32].try_into()?;
    if transcript==[0;32]||transcript==primary{bail!("invalid QUIC appflow class binding");}
    Ok((transcript,secretbox::Key(bytes[32..].try_into()?)))
}

pub(super) async fn bind(conn:&Connection,session:Id,attempt:Id,primary:Id,controller:bool,local:SocketAddr)->ResultType<AppFlowLanes>{
    let mut requests=Vec::with_capacity(CLASS_COUNT);
    // Stream IDs have fixed class order. The primary and bridge-control
    // handshakes have already finished; never race these accepts.
    for class in 0..CLASS_COUNT{
        let (transcript,key)=class_binding(conn,session,attempt,primary,class)?;
        let (mut tx,mut rx)=if controller{conn.open_bi().await?}else{conn.accept_bi().await?};
        tx.set_priority(class_priority(class))?;
        if controller{
            tx.write_all(&transcript).await?;
        }else{
            let mut actual=[0;32];rx.read_exact(&mut actual).await?;
            if actual!=transcript{bail!("QUIC appflow class opening mismatch");}
            tx.write_all(&transcript).await?;
        }
        requests.push((tx,rx,transcript,key));
    }
    let mut lanes=Vec::with_capacity(CLASS_COUNT);
    for (tx,mut rx,transcript,key) in requests{
        if controller{
            let mut reply=[0;32];rx.read_exact(&mut reply).await?;
            if reply!=transcript{bail!("QUIC appflow class reply mismatch");}
        }
        let mut stream=FramedStream::from(ClassIo{tx,rx},local);
        stream.set_key_split(key,controller,&KxTranscript{
            initiator_pk:&primary,responder_pk:&transcript,advertised:1,picked:1,
        })?;
        stream.codec_mut().set_max_packet_length(24*1024);
        lanes.push(stream);
    }
    lanes.try_into().map_err(|_|anyhow!("QUIC appflow class lane count"))
}

#[cfg(test)]
#[path="quic_appflow_lane_lab.rs"]
mod lab;
#[cfg(test)]
pub(in crate::zzlink) use lab::local_pair as fixture_pair;