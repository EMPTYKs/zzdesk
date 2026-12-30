//! Owner-bound short-term STUN Binding proof. RFC 8489 framing/integrity,
//! RFC 5780 PADDING. Not a public STUN service or an ICE implementation.
//! Both peers know the exact per-attempt key before any request. A valid
//! response proves only the UDP transaction, never QUIC admission.
use super::*;
const COOKIE: [u8; 4] = [0x21, 0x12, 0xa4, 0x42];
const HDR: usize = 20;
const MI: u16 = 0x001c;
const FINGERPRINT: u16 = 0x8028;
const USER: u16 = 0x0006;
const XOR: u16 = 0x0020;
const PADDING: u16 = 0x0026;
const REQUEST: u16 = 0x0001;
const RESPONSE: u16 = 0x0101;
type Tx = [u8; 12];

fn username(role: u8) -> [u8; 8] {
    let mut name = *b"zzlink-0";
    name[7] = b'0' + role;
    name
}
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}
fn attr(bytes: &mut Vec<u8>, kind: u16, data: &[u8]) {
    bytes.extend(kind.to_be_bytes());
    bytes.extend((data.len() as u16).to_be_bytes());
    bytes.extend_from_slice(data);
    while bytes.len() % 4 != 0 {
        bytes.push(0);
    }
}
fn header(kind: u16, tx: Tx) -> Vec<u8> {
    let mut out = kind.to_be_bytes().to_vec();
    out.extend([0, 0]);
    out.extend(COOKIE);
    out.extend(tx);
    out
}
fn length(bytes: &mut [u8], end: usize) {
    bytes[2..4].copy_from_slice(&((end - HDR) as u16).to_be_bytes());
}
fn finish(mut out: Vec<u8>, key: &mac::Key, large: bool) -> ResultType<Vec<u8>> {
    if large {
        let pad = PROBE_MTU
            .checked_sub(out.len() + 4 + 36 + 8)
            .ok_or_else(|| anyhow!("STUN padding overflow"))?;
        if pad % 4 != 0 {
            bail!("STUN padding alignment");
        }
        attr(&mut out, PADDING, &vec![0; pad]);
    }
    let end = out.len() + 36;
    length(&mut out, end);
    let tag = mac::authenticate(&out, key);
    attr(&mut out, MI, &tag.0);
    let end = out.len() + 8;
    length(&mut out, end);
    let crc = crc32(&out) ^ 0x5354_554e;
    attr(&mut out, FINGERPRINT, &crc.to_be_bytes());
    if large && out.len() != PROBE_MTU {
        bail!("STUN MTU shape");
    }
    Ok(out)
}
pub(super) fn tx() -> Id {
    let mut id = [0u8; 32];
    id[..12].copy_from_slice(&randombytes::randombytes(12));
    id
}
pub(super) fn request(key: &mac::Key, role: u8, kind: u8, n: &Id) -> ResultType<Vec<u8>> {
    if !matches!(role, 1 | 2) || !matches!(kind, 1 | 3) || n[12..] != [0; 20] {
        bail!("invalid STUN probe request");
    }
    let mut out = header(REQUEST, n[..12].try_into()?);
    attr(&mut out, USER, &username(role));
    finish(out, key, kind == 3)
}
pub(super) fn response(key: &mac::Key, kind: u8, n: &Id, from: SocketAddr) -> ResultType<Vec<u8>> {
    let SocketAddr::V4(addr) = from else {
        bail!("STUN probe expects IPv4");
    };
    if !matches!(kind, 2 | 4) || n[12..] != [0; 20] {
        bail!("invalid STUN probe response");
    }
    let mut out = header(RESPONSE, n[..12].try_into()?);
    let mut xor = vec![0, 1];
    xor.extend((addr.port() ^ u16::from_be_bytes([COOKIE[0], COOKIE[1]])).to_be_bytes());
    xor.extend(addr.ip().octets().iter().zip(COOKIE).map(|(a, b)| *a ^ b));
    attr(&mut out, XOR, &xor);
    finish(out, key, kind == 4)
}
pub(super) fn parse(key: &mac::Key, remote_role: u8, bytes: &[u8]) -> Option<(u8, Id)> {
    if bytes.len() < HDR + 12 + 36 + 8
        || bytes.len() > PROBE_MTU
        || bytes.len() % 4 != 0
        || bytes[4..8] != COOKIE
        || u16::from_be_bytes(bytes[2..4].try_into().ok()?) as usize + HDR != bytes.len()
    {
        return None;
    }
    let typ = u16::from_be_bytes(bytes[..2].try_into().ok()?);
    if !matches!(typ, REQUEST | RESPONSE) {
        return None;
    }
    let mut off = HDR;
    let mut primary = false;
    let mut padding = false;
    let mut integrity = false;
    while off < bytes.len() {
        let kind = u16::from_be_bytes(bytes.get(off..off + 2)?.try_into().ok()?);
        let size = u16::from_be_bytes(bytes.get(off + 2..off + 4)?.try_into().ok()?) as usize;
        let end = off + 4 + size;
        let next = off + 4 + (size + 3) / 4 * 4;
        let data = bytes.get(off + 4..end)?;
        if next > bytes.len() {
            return None;
        }
        match kind {
            USER if typ == REQUEST
                && !primary
                && !padding
                && !integrity
                && data == username(remote_role) =>
            {
                primary = true
            }
            XOR if typ == RESPONSE
                && !primary
                && !padding
                && !integrity
                && data.len() == 8
                && data[..2] == [0, 1] =>
            {
                primary = true
            }
            PADDING
                if primary
                    && !padding
                    && !integrity
                    && bytes.len() == PROBE_MTU
                    && data.iter().all(|x| *x == 0) =>
            {
                padding = true
            }
            MI if primary && !integrity && size == 32 => {
                let mut covered = bytes[..off].to_vec();
                length(&mut covered, next);
                if !mac::verify(&mac::Tag::from_slice(data)?, &covered, key) {
                    return None;
                }
                integrity = true;
            }
            FINGERPRINT if primary && integrity && size == 4 && next == bytes.len() => {
                let expected = crc32(&bytes[..off]) ^ 0x5354_554e;
                if data != expected.to_be_bytes() || padding != (bytes.len() == PROBE_MTU) {
                    return None;
                }
                let mut id = [0; 32];
                id[..12].copy_from_slice(&bytes[8..20]);
                return Some((
                    match (typ, padding) {
                        (REQUEST, false) => 1,
                        (REQUEST, true) => 3,
                        (RESPONSE, false) => 2,
                        _ => 4,
                    },
                    id,
                ));
            }
            _ => return None,
        }
        off = next;
    }
    None
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_hmac_crc_wire_vector_matches() {
        let key = mac::Key([17; 32]);
        let mut n = [0; 32];
        for i in 0..12 {
            n[i] = i as u8;
        }
        // Independently computed with Python stdlib hmac and crc32.
        let expected="000100382112a442000102030405060708090a0b000600087a7a6c696e6b2d31001c0020d1e1c0cfc870e3d142dd1de0f3ff5498bb79ab6c6d312c884370fe7c38c6d8ce80280004a939943c";
        let expected: Vec<u8> = (0..expected.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&expected[i..i + 2], 16).unwrap())
            .collect();
        hbb_common::sodiumoxide::init().unwrap();
        assert_eq!(request(&key, 1, 1, &n).unwrap(), expected);
        assert_eq!(parse(&key, 1, &expected), Some((1, n)));
    }
    #[test]
    fn exact_stun_integrity_and_mtu_are_strict() {
        hbb_common::sodiumoxide::init().unwrap();
        let k = mac::gen_key();
        let wrong = mac::gen_key();
        let n = tx();
        let addr = "127.0.0.1:12345".parse().unwrap();
        for kind in [1, 2, 3, 4] {
            let data = if kind % 2 == 1 {
                request(&k, 1, kind, &n).unwrap()
            } else {
                response(&k, kind, &n, addr).unwrap()
            };
            assert_eq!(data.len() == 1200, kind >= 3);
            assert_eq!(parse(&k, 1, &data), Some((kind, n)));
            assert!(parse(&wrong, 1, &data).is_none());
            if kind % 2 == 1 {
                assert!(parse(&k, 2, &data).is_none());
            }
            for i in [0, 2, 4, 8, 20, data.len() - 10, data.len() - 1] {
                let mut changed = data.clone();
                changed[i] ^= 1;
                assert!(parse(&k, 1, &changed).is_none());
            }
            assert!(parse(&k, 1, &data[..data.len() - 1]).is_none());
        }
    }
    #[tokio::test]
    async fn real_udp_stun_transactions_require_same_peer_and_then_mtu() {
        hbb_common::sodiumoxide::init().unwrap();
        let key = mac::gen_key();
        let a = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let b = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let dest = b.local_addr().unwrap();
        let origin = a.local_addr().unwrap();
        for kind in [1, 3] {
            let n = tx();
            let wire = request(&key, 1, kind, &n).unwrap();
            a.send_to(&wire, dest).await.unwrap();
            let mut buf = [0; 1201];
            let (count, source) = timeout(Duration::from_secs(1), b.recv_from(&mut buf))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(source, origin);
            assert_eq!(parse(&key, 1, &buf[..count]), Some((kind, n)));
            b.send_to(&response(&key, kind + 1, &n, source).unwrap(), origin)
                .await
                .unwrap();
            let (count, source) = timeout(Duration::from_secs(1), a.recv_from(&mut buf))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(source, dest);
            assert_eq!(parse(&key, 2, &buf[..count]), Some((kind + 1, n)));
        }
    }
}
