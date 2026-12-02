//! Getting through home routers: STUN (learn our internet address) and
//! UPnP (ask the router to open our UDP port). Only used when the user turns
//! on "Connect over the internet".

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream, ToSocketAddrs, UdpSocket};
use std::time::Duration;

pub const STUN_SERVERS: [&str; 2] = ["stun.l.google.com:19302", "stun.cloudflare.com:3478"];
const COOKIE: [u8; 4] = [0x21, 0x12, 0xA4, 0x42];

/// A STUN Binding Request with the given transaction id.
pub fn stun_request(txid: &[u8; 12]) -> Vec<u8> {
    let mut v = vec![0x00, 0x01, 0x00, 0x00];
    v.extend_from_slice(&COOKIE);
    v.extend_from_slice(txid);
    v
}

pub fn is_stun(buf: &[u8]) -> bool {
    buf.len() >= 20 && buf[4..8] == COOKIE && buf[0] & 0xC0 == 0
}

/// Parse a Binding Success Response; returns (transaction id, mapped address).
pub fn stun_parse(buf: &[u8]) -> Option<([u8; 12], SocketAddrV4)> {
    if !is_stun(buf) || buf[0] != 0x01 || buf[1] != 0x01 {
        return None;
    }
    let txid: [u8; 12] = buf[8..20].try_into().ok()?;
    let len = u16::from_be_bytes([buf[2], buf[3]]) as usize;
    let attrs = buf.get(20..20 + len)?;
    let mut i = 0;
    let mut plain = None;
    while i + 4 <= attrs.len() {
        let t = u16::from_be_bytes([attrs[i], attrs[i + 1]]);
        let l = u16::from_be_bytes([attrs[i + 2], attrs[i + 3]]) as usize;
        let v = attrs.get(i + 4..i + 4 + l)?;
        if (t == 0x0020 || t == 0x0001) && l >= 8 && v[1] == 0x01 {
            let mut port = u16::from_be_bytes([v[2], v[3]]);
            let mut ip = [v[4], v[5], v[6], v[7]];
            if t == 0x0020 {
                port ^= 0x2112;
                for k in 0..4 {
                    ip[k] ^= COOKIE[k];
                }
                return Some((txid, SocketAddrV4::new(Ipv4Addr::from(ip), port)));
            }
            plain = Some(SocketAddrV4::new(Ipv4Addr::from(ip), port));
        }
        i += 4 + ((l + 3) & !3);
    }
    plain.map(|a| (txid, a))
}

pub fn resolve_v4(host: &str) -> Option<SocketAddr> {
    host.to_socket_addrs().ok()?.find(|a| a.is_ipv4())
}

// ------------------------------------------------------------------ UPnP

/// Ask the router to forward UDP `port` to this PC. Returns a short status.
pub fn upnp_map(local_ip: Ipv4Addr, port: u16) -> Result<String, String> {
    let location = ssdp_find().ok_or("No router answered (UPnP is off or not supported)")?;
    let (host, path) = split_url(&location).ok_or("Router gave a bad address")?;
    let desc = http(&host, "GET", &path, None, None)?;
    let (service, control) = find_service(&desc).ok_or("Router has no port-forwarding service")?;
    let body = format!(
        "<NewRemoteHost></NewRemoteHost><NewExternalPort>{port}</NewExternalPort><NewProtocol>UDP</NewProtocol>\
         <NewInternalPort>{port}</NewInternalPort><NewInternalClient>{local_ip}</NewInternalClient>\
         <NewEnabled>1</NewEnabled><NewPortMappingDescription>Atlas Voice</NewPortMappingDescription>\
         <NewLeaseDuration>3600</NewLeaseDuration>"
    );
    let ctl_path = if control.starts_with("http") { split_url(&control).map(|x| x.1).unwrap_or(control) } else { control };
    soap(&host, &ctl_path, &service, "AddPortMapping", &body)?;
    Ok(format!("Router opened UDP port {port}"))
}

fn ssdp_find() -> Option<String> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.set_read_timeout(Some(Duration::from_millis(700))).ok()?;
    for st in ["urn:schemas-upnp-org:device:InternetGatewayDevice:1", "urn:schemas-upnp-org:service:WANIPConnection:1"] {
        let msg = format!("M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {st}\r\n\r\n");
        for _ in 0..2 {
            let _ = s.send_to(msg.as_bytes(), "239.255.255.250:1900");
            let mut buf = [0u8; 2048];
            while let Ok((n, _)) = s.recv_from(&mut buf) {
                let text = String::from_utf8_lossy(&buf[..n]);
                for line in text.lines() {
                    if let Some(rest) = line.strip_prefix("LOCATION:").or_else(|| line.strip_prefix("Location:")).or_else(|| line.strip_prefix("location:")) {
                        return Some(rest.trim().to_string());
                    }
                }
            }
        }
    }
    None
}

fn split_url(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("http://")?;
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    Some((host.to_string(), path.to_string()))
}

fn find_service(xml: &str) -> Option<(String, String)> {
    for kind in ["WANIPConnection:2", "WANIPConnection:1", "WANPPPConnection:1"] {
        let st = format!("urn:schemas-upnp-org:service:{kind}");
        if let Some(i) = xml.find(&st) {
            let after = &xml[i..];
            let a = after.find("<controlURL>")? + "<controlURL>".len();
            let b = after[a..].find("</controlURL>")? + a;
            return Some((st, after[a..b].trim().to_string()));
        }
    }
    None
}

fn soap(host: &str, path: &str, service: &str, action: &str, args: &str) -> Result<String, String> {
    let body = format!(
        "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{service}\">{args}</u:{action}></s:Body></s:Envelope>"
    );
    http(host, "POST", path, Some(&format!("\"{service}#{action}\"")), Some(&body))
}

/// Tiny HTTP/1.0 client for the router (plain HTTP on the local network only).
fn http(host: &str, method: &str, path: &str, soap_action: Option<&str>, body: Option<&str>) -> Result<String, String> {
    let addr = resolve_v4(host).ok_or("Can't reach the router")?;
    if !crate::crypto::is_local(&addr) {
        return Err("Router address isn't on this network".into());
    }
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok();
    let body = body.unwrap_or("");
    let mut req = format!("{method} {path} HTTP/1.0\r\nHost: {host}\r\nContent-Length: {}\r\n", body.len());
    if let Some(a) = soap_action {
        req.push_str(&format!("Content-Type: text/xml; charset=\"utf-8\"\r\nSOAPAction: {a}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut resp = Vec::new();
    let _ = s.take(256 * 1024).read_to_end(&mut resp);
    let text = String::from_utf8_lossy(&resp).to_string();
    let ok = text.lines().next().map(|l| l.contains(" 200")).unwrap_or(false);
    if !ok {
        let code = text.lines().next().unwrap_or("no answer").to_string();
        let detail = text.find("<errorDescription>").and_then(|i| {
            let a = i + "<errorDescription>".len();
            text[a..].find('<').map(|b| text[a..a + b].to_string())
        });
        return Err(detail.unwrap_or(code));
    }
    Ok(text)
}
