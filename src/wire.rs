//! Lyris v1. Size bounds are checked before allocating any peer-provided length.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, SocketAddr};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}
pub type Stream = Box<dyn Io>;
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq, Hash)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub host: String,
    pub port: u16,
}
impl Target {
    pub fn new(host: String, port: u16) -> Result<Self> {
        ensure!(
            port != 0 && !host.is_empty() && host.len() <= 253,
            "bad target"
        );
        if host.parse::<IpAddr>().is_err() {
            ensure!(
                host.strip_suffix('.')
                    .unwrap_or(&host)
                    .split('.')
                    .all(|l| !l.is_empty()
                        && l.len() <= 63
                        && l.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')),
                "invalid hostname"
            );
        }
        Ok(Self { host, port })
    }
    pub fn authority(&self) -> String {
        if let Ok(ip) = self.host.parse::<IpAddr>() {
            SocketAddr::new(ip, self.port).to_string()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
    pub fn parse(s: &str) -> Result<Self> {
        if let Ok(a) = s.parse::<SocketAddr>() {
            return Self::new(a.ip().to_string(), a.port());
        }
        let (h, p) = s.rsplit_once(':').context("missing port")?;
        Self::new(h.into(), p.parse()?)
    }
    pub fn binary(&self) -> Vec<u8> {
        let mut b = vec![];
        match self.host.parse::<IpAddr>() {
            Ok(IpAddr::V4(ip)) => {
                b.push(1);
                b.extend(ip.octets())
            }
            Ok(IpAddr::V6(ip)) => {
                b.push(4);
                b.extend(ip.octets())
            }
            Err(_) => {
                b.push(3);
                b.push(self.host.len() as u8);
                b.extend(self.host.as_bytes())
            }
        }
        b.extend(self.port.to_be_bytes());
        b
    }
    pub async fn read(r: &mut (impl AsyncRead + Unpin)) -> Result<Self> {
        let host = match r.read_u8().await? {
            1 => std::net::Ipv4Addr::from(r.read_u32().await?).to_string(),
            4 => std::net::Ipv6Addr::from(r.read_u128().await?).to_string(),
            3 => {
                let mut v = vec![0; r.read_u8().await? as usize];
                r.read_exact(&mut v).await?;
                String::from_utf8(v)?
            }
            _ => bail!("unknown address type"),
        };
        Self::new(host, r.read_u16().await?)
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Hello { version: u8, datagram: bool },
    Tcp { target: Target, hops: u8 },
    Udp { target: Target, id: u64, hops: u8 },
    Dns { hops: u8 },
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Reply {
    pub code: u16,
    pub datagram: bool,
}
pub async fn read(r: &mut (impl AsyncRead + Unpin), max: usize) -> Result<Vec<u8>> {
    let n = r.read_u32().await? as usize;
    ensure!(n <= max, "oversized frame");
    let mut data = vec![0; n];
    r.read_exact(&mut data).await?;
    Ok(data)
}
pub async fn write(w: &mut (impl AsyncWrite + Unpin), data: &[u8]) -> Result<()> {
    ensure!(data.len() <= 65535, "oversized frame");
    // One small frame should not turn into two TLS records or two
    // independent TCP writes separated by a delayed acknowledgement.
    if data.len() <= 512 {
        let mut buf = [0; 516];
        buf[..4].copy_from_slice(&(data.len() as u32).to_be_bytes());
        buf[4..4 + data.len()].copy_from_slice(data);
        w.write_all(&buf[..4 + data.len()]).await?;
    } else {
        w.write_u32(data.len() as u32).await?;
        w.write_all(data).await?;
    }
    w.flush().await?;
    Ok(())
}
pub async fn send(w: &mut (impl AsyncWrite + Unpin), body: &impl Serialize) -> Result<()> {
    write(w, &serde_json::to_vec(body)?).await
}
pub async fn get<T: serde::de::DeserializeOwned>(r: &mut (impl AsyncRead + Unpin)) -> Result<T> {
    Ok(serde_json::from_slice(&read(r, 4096).await?)?)
}
pub async fn request(s: &mut Stream, req: Request) -> Result<Reply> {
    send(s, &req).await?;
    reply(s).await
}
/// A peer answered this one request with a protocol-level refusal. The
/// transport and any shared session stay usable for every other flow.
#[derive(Debug)]
pub struct Refused(pub u16);
impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "peer rejected request (code {})", self.0)
    }
}
impl std::error::Error for Refused {}
pub async fn reply(s: &mut Stream) -> Result<Reply> {
    let reply: Reply = get(s).await?;
    if reply.code != 0 {
        return Err(Refused(reply.code).into());
    }
    Ok(reply)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_refusal_is_a_typed_error() -> Result<()> {
        let mut framed = Vec::new();
        send(
            &mut framed,
            &Reply {
                code: 2,
                datagram: false,
            },
        )
        .await?;
        let mut s: Stream = Box::new(std::io::Cursor::new(framed));
        let err = reply(&mut s).await.unwrap_err();
        assert_eq!(err.downcast_ref::<Refused>().map(|r| r.0), Some(2));
        assert_eq!(err.to_string(), "peer rejected request (code 2)");
        Ok(())
    }
    #[tokio::test]
    async fn framed_datagrams_preserve_boundaries() -> Result<()> {
        let mut buf = Vec::new();
        for len in [0, 512, 513, 1452, 1500, 1501, 65507] {
            write(&mut buf, &vec![42; len]).await?;
        }
        let mut frames = buf.as_slice();
        for len in [0, 512, 513, 1452, 1500, 1501, 65507] {
            assert_eq!(read(&mut frames, 65507).await?, vec![42; len]);
        }
        assert!(frames.is_empty());
        Ok(())
    }
    #[tokio::test]
    async fn bounded() {
        for host in ["example.org", "::1", "192.0.2.1"] {
            let t = Target::new(host.into(), 443).unwrap();
            assert_eq!(Target::read(&mut t.binary().as_slice()).await.unwrap(), t);
        }
        assert!(Target::new("example.org..".into(), 80).is_err());
        assert!(Target::new("a\r\nx:123".into(), 80).is_err());
        assert!(read(&mut &[255u8; 4][..], 100).await.is_err());
        assert!(read(&mut &[0u8, 0, 0, 3, 1][..], 3).await.is_err());
    }
}

#[cfg(test)]
mod fuzz {
    use super::*;
    use rand::{Rng, RngCore, SeedableRng};

    #[tokio::test]
    async fn mutated_control_and_address_frames() {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x4c59524953);
        let seed = br#"{"op":"tcp","target":{"host":"example.org","port":443},"hops":0}"#;
        let mut raw = vec![0; 1024];
        for i in 0..8192 {
            rng.fill_bytes(&mut raw);
            let len = if i % 2 == 0 {
                seed.len()
            } else {
                rng.random_range(0..raw.len() - 4)
            };
            if i % 2 == 0 {
                raw[4..4 + len].copy_from_slice(seed);
                let pos = rng.random_range(4..len + 4);
                raw[pos] ^= 1 << (i % 8);
            }
            if i % 3 != 0 {
                raw[..4].copy_from_slice(&(len as u32).to_be_bytes());
            }
            let mut framed = &raw[..len + 4];
            if let Ok(req) = get::<Request>(&mut framed).await {
                assert!(framed.is_empty());
                let again = serde_json::to_vec(&req).unwrap();
                assert!(serde_json::from_slice::<Request>(&again).is_ok());
            }
            raw[0] = [1, 3, 4, 5][i % 4];
            if let Ok(target) = Target::read(&mut &raw[..len + 4]).await {
                assert!(target.port > 0 && target.host.len() <= 253);
                assert_eq!(
                    Target::read(&mut target.binary().as_slice()).await.unwrap(),
                    target
                );
            }
        }
    }
}
