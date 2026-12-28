//! Ways for friends outside the home network to reach a server.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::time::{Duration, Instant};

use igd_next::{AddPortError, Gateway, PortMappingProtocol::TCP, SearchError, SearchOptions, search_gateway};

use super::server::{Server, Status};

/// How long the router keeps the port open if we vanish without closing it.
const LEASE: Duration = Duration::from_secs(2 * 60 * 60);

/// The state of the automatic router setup.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Router {
    #[default]
    Off,
    Working,
    /// Open to the internet at this address.
    Open(String),
    Failed(String),
}

impl Router {
    fn is_busy(&self) -> bool {
        matches!(self, Router::Working | Router::Open(_))
    }
}

/// Ask the router (over UPnP) to pass players through to this server, for as long
/// as the server runs and the setting stays on.
pub fn open_router(server: Arc<Server>) {
    let begun = server.update(|l| {
        let begin = l.status == Status::Running && !l.router.is_busy();
        if begin {
            l.router = Router::Working;
        }
        begin
    });
    if !begun {
        return;
    }
    std::thread::spawn(move || {
        let wanted = || server.status() == Status::Running && server.config().open_router;
        let mut options = SearchOptions::default();
        options.timeout = Some(Duration::from_secs(6));
        let end = match Opening::new(server.port(), options) {
            Ok(opening) => {
                server.update(|l| l.router = Router::Open(opening.address.clone()));
                let end = opening.keep(wanted);
                opening.close();
                end
            }
            Err(why) => Router::Failed(why),
        };
        let closed = end == Router::Off;
        server.update(|l| l.router = if l.status == Status::Running { end } else { Router::Off });
        // It may have restarted while the router was still closing the port.
        if closed && wanted() {
            open_router(server);
        }
    });
}

struct Opening {
    gateway: Gateway,
    local: SocketAddr,
    outside_port: u16,
    lease: u32,
    address: String,
}

impl Opening {
    fn new(port: u16, options: SearchOptions) -> Result<Self, String> {
        let gateway = search_gateway(options).map_err(|e| match e {
            SearchError::NoResponseWithinTimeout => {
                "Your router didn't answer. Automatic setup, called UPnP, may be switched off in its settings.".to_owned()
            }
            other => format!("Your router can't be set up automatically: {other}"),
        })?;
        let outside = gateway.get_external_ip().map_err(|e| format!("Your router didn't share its internet address: {e}"))?;
        if !is_public(outside) {
            return Err("Your internet provider shares one address between several homes, so friends can't reach your router directly. Try one of the other ways.".into());
        }
        let local = local_ip_towards(gateway.addr)
            .map(|ip| SocketAddr::new(ip, port))
            .ok_or("This computer isn't connected to the router.")?;

        let mut opening = Self { gateway, local, outside_port: port, lease: LEASE.as_secs() as u32, address: String::new() };
        opening.request().map_err(|e| format!("Your router refused to open the port: {e}"))?;
        opening.address = match opening.outside_port {
            25565 => outside.to_string(),
            other => SocketAddr::new(outside, other).to_string(),
        };
        Ok(opening)
    }

    fn request(&mut self) -> Result<(), AddPortError> {
        // If something else at home uses this port, try a few others.
        for port in (0..=20).filter_map(|n| self.outside_port.checked_add(n)) {
            let ask = |lease| self.gateway.add_port(TCP, port, self.local, lease, "Scamper");
            let mut answer = ask(self.lease);
            // Older routers can only open a port until told to close it.
            if matches!(answer, Err(AddPortError::OnlyPermanentLeasesSupported)) {
                self.lease = 0;
                answer = ask(0);
            }
            match answer {
                Err(AddPortError::PortInUse) => {}
                Err(e) => return Err(e),
                Ok(()) => {
                    self.outside_port = port;
                    return Ok(());
                }
            }
        }
        Err(AddPortError::PortInUse)
    }

    /// Wait, renewing the lease now and then.
    fn keep(&self, wanted: impl Fn() -> bool) -> Router {
        let mut renewed = Instant::now();
        while wanted() {
            std::thread::sleep(Duration::from_millis(250));
            if self.lease > 0 && renewed.elapsed() > LEASE / 3 {
                renewed = Instant::now();
                // A failure isn't final: the lease still has time to try again twice.
                let _ = self.gateway.add_port(TCP, self.outside_port, self.local, self.lease, "Scamper");
            }
        }
        Router::Off
    }

    fn close(&self) {
        let _ = self.gateway.remove_port(TCP, self.outside_port);
    }
}

/// This computer's address on the network that `other` is on. Sends nothing.
fn local_ip_towards(other: SocketAddr) -> Option<IpAddr> {
    let any: IpAddr = if other.is_ipv4() { Ipv4Addr::UNSPECIFIED.into() } else { std::net::Ipv6Addr::UNSPECIFIED.into() };
    let socket = UdpSocket::bind((any, 0)).ok()?;
    socket.connect(other).ok()?;
    Some(socket.local_addr().ok()?.ip()).filter(|ip| !ip.is_unspecified())
}

/// This computer's address on the local network, if it has one.
pub fn lan_ip() -> Option<IpAddr> {
    local_ip_towards(SocketAddr::from(([192, 0, 2, 1], 9))).filter(|ip| !ip.is_loopback() && !is_tailscale(*ip))
}

/// This computer's address on Tailscale, if it's running.
pub fn tailscale_ip() -> Option<IpAddr> {
    // Tailscale answers to this address on every computer that has it.
    local_ip_towards(SocketAddr::from(([100, 100, 100, 100], 9))).filter(|ip| is_tailscale(*ip))
}

/// 100.64.0.0/10, which Tailscale and internet providers' shared networks use.
fn is_shared(ip: Ipv4Addr) -> bool {
    ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64
}

fn is_tailscale(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(ip) if is_shared(ip))
}

fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            !(ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || is_shared(ip))
        }
        IpAddr::V6(ip) => ip.segments()[0] & 0xe000 == 0x2000,
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::Mutex;

    use super::*;
    use crate::core::lock;

    #[test]
    fn knows_which_addresses_friends_can_reach() {
        let public = |ip: &str| is_public(ip.parse().unwrap());
        assert!(public("81.2.69.142") && public("100.128.0.1") && public("2001:db8::1"));
        for ip in ["192.168.1.1", "10.0.0.4", "172.16.0.1", "100.64.0.1", "100.127.255.255", "169.254.1.1", "fe80::1"] {
            assert!(!public(ip), "{ip}");
        }
    }

    /// A pretend router. Returns how to find it, and the ports it has open.
    fn router(outside: &'static str, taken: u16, only_permanent: bool) -> (SearchOptions, Arc<Mutex<Vec<u16>>>) {
        const SERVICE: &str = "urn:schemas-upnp-org:service:WANIPConnection:1";
        let web = TcpListener::bind("127.0.0.1:0").unwrap();
        let search = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut options = SearchOptions::default();
        options.broadcast_address = search.local_addr().unwrap();
        options.timeout = Some(Duration::from_secs(3));
        // It normally ignores anything claiming to be a router on this very computer.
        options.allowed_gateway_ips = vec![Ipv4Addr::LOCALHOST.into()];

        let location = format!("HTTP/1.1 200 OK\r\nLOCATION: http://{}/about.xml\r\n\r\n", web.local_addr().unwrap());
        std::thread::spawn(move || {
            while let Ok((_, from)) = search.recv_from(&mut [0; 1500]) {
                let _ = search.send_to(location.as_bytes(), from);
            }
        });

        let open = Arc::new(Mutex::new(Vec::new()));
        let ports = open.clone();
        std::thread::spawn(move || {
            for stream in web.incoming().flatten() {
                let mut reader = BufReader::new(stream);
                let (mut head, mut length) = (String::new(), 0);
                while !head.ends_with("\r\n\r\n") && reader.read_line(&mut head).unwrap() > 0 {}
                for line in head.lines() {
                    if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let body = String::from_utf8(body).unwrap();
                let value = |tag: &str| -> u32 {
                    let rest = body.split_once(&format!("<{tag}>")).unwrap().1;
                    rest.split_once('<').unwrap().0.parse().unwrap()
                };
                let fail = |code: u16| {
                    let detail = format!("<detail><UPnPError xmlns=\"urn:schemas-upnp-org:control-1-0\"><errorCode>{code}</errorCode><errorDescription>No</errorDescription></UPnPError></detail>");
                    (500, format!("<s:Fault><faultcode>s:Client</faultcode><faultstring>UPnPError</faultstring>{detail}</s:Fault>"))
                };
                let ok = |action: &str, inside: &str| (200, format!("<u:{action}Response xmlns:u=\"{SERVICE}\">{inside}</u:{action}Response>"));
                let (code, text) = if head.starts_with("GET /about.xml") {
                    (200, format!("<root><device><deviceList><device><deviceList><device><serviceList><service><serviceType>{SERVICE}</serviceType><controlURL>/control</controlURL><SCPDURL>/actions.xml</SCPDURL></service></serviceList></device></deviceList></device></deviceList></device></root>"))
                } else if head.starts_with("GET") {
                    let argument = |name: &str| format!("<argument><name>{name}</name><direction>in</direction></argument>");
                    let action = |name: &str, all: &[&str]| format!("<action><name>{name}</name><argumentList>{}</argumentList></action>", all.iter().map(|a| argument(a)).collect::<String>());
                    let add = action("AddPortMapping", &["NewRemoteHost", "NewExternalPort", "NewProtocol", "NewInternalPort", "NewInternalClient", "NewEnabled", "NewPortMappingDescription", "NewLeaseDuration"]);
                    let delete = action("DeletePortMapping", &["NewRemoteHost", "NewExternalPort", "NewProtocol"]);
                    (200, format!("<scpd><actionList>{add}{delete}</actionList></scpd>"))
                } else {
                    let (code, inside) = if head.contains("GetExternalIPAddress") {
                        ok("GetExternalIPAddress", &format!("<NewExternalIPAddress>{outside}</NewExternalIPAddress>"))
                    } else if head.contains("DeletePortMapping") {
                        lock(&ports).retain(|p| u32::from(*p) != value("NewExternalPort"));
                        ok("DeletePortMapping", "")
                    } else if only_permanent && value("NewLeaseDuration") > 0 {
                        fail(725)
                    } else if value("NewExternalPort") == u32::from(taken) {
                        fail(718)
                    } else {
                        lock(&ports).push(value("NewExternalPort") as u16);
                        ok("AddPortMapping", "")
                    };
                    (code, format!("<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body>{inside}</s:Body></s:Envelope>"))
                };
                let text = format!("<?xml version=\"1.0\"?>{text}");
                let _ = write!(reader.get_mut(), "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
            }
        });
        (options, open)
    }

    #[test]
    fn opens_and_closes_a_router() {
        let (options, open) = router("81.2.69.142", 0, false);
        let opening = Opening::new(25565, options).unwrap();
        assert_eq!((opening.address.as_str(), opening.lease), ("81.2.69.142", 7200));
        assert_eq!(*lock(&open), [25565]);
        assert_eq!(opening.keep(|| false), Router::Off);
        opening.close();
        assert!(lock(&open).is_empty());
    }

    #[test]
    fn copes_with_awkward_routers() {
        // An old one that can't open a port for a limited time, with the port in use.
        let (options, open) = router("81.2.69.142", 25565, true);
        let opening = Opening::new(25565, options).unwrap();
        assert_eq!((opening.address.as_str(), opening.lease), ("81.2.69.142:25566", 0));
        assert_eq!(*lock(&open), [25566]);

        // One behind another, where opening a port would achieve nothing.
        let (options, open) = router("100.70.1.2", 0, false);
        let why = Opening::new(25565, options).err().unwrap();
        assert!(why.contains("shares one address"), "{why}");
        assert!(lock(&open).is_empty());

        let mut nobody = SearchOptions::default();
        let quiet = UdpSocket::bind("127.0.0.1:0").unwrap();
        nobody.broadcast_address = quiet.local_addr().unwrap();
        nobody.timeout = Some(Duration::from_millis(300));
        assert!(Opening::new(25565, nobody).err().unwrap().contains("didn't answer"));
    }
}
