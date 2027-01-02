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
