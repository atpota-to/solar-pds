//! Requests to an address a stranger chose, such as the document an app
//! names itself by. Left to choose freely, a stranger could have the server
//! ask things that answer it and would not answer them: the router, a
//! camera, a cloud provider's settings, the server itself.
//!
//! So the URL has to be `https` on port 443, with a name for its host. The
//! name is looked up once, every address it gives has to be one that anyone
//! on the internet could reach, and the connection goes to one of those
//! addresses: the name is not looked up again, or it could give another
//! answer the second time.
//!
//! With IPv6 a home's devices have public addresses too, and what keeps
//! others from them is the router, which does not stand between them and
//! this server. So an IPv6 address in the network this machine is in is not
//! connected to either. A home's one public IPv4 address is the router's,
//! and this machine does not know it: a name can still have the server
//! knock there.

use crate::deadline::{Lookups, MAX_LOOKUPS, MAX_SPACE_LOOKUPS};
use crate::{Answer, Error, Limits, Reach, Target, request_to, system_lookup, target, tls_config};
use rustls::ClientConfig;
use rustls::client::Resumption;
use solarpds_syntax::Handle;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long a request may take in all when the caller sets no deadline. A
/// stranger's server is never waited for without one.
const WHOLE: Duration = Duration::from_secs(30);

/// The longest URL asked. Client ids and the addresses of records are a few
/// hundred bytes.
const MAX_URL: usize = 2048;

/// Only where anyone could go.
static PUBLIC: Reach = Reach {
    lookup: system_lookup,
    lookups: {
        static LOOKUPS: Lookups = Lookups::up_to(MAX_LOOKUPS);
        &LOOKUPS
    },
    allowed: Some(is_public),
    own: own_address,
    tls: tls_keeping_nothing,
};

/// The same places, with another count of the lookups on the way there.
static FOR_SPACES: Reach = Reach {
    lookups: {
        static LOOKUPS: Lookups = Lookups::up_to(MAX_SPACE_LOOKUPS);
        &LOOKUPS
    },
    ..PUBLIC
};

/// The IPv6 address of this machine that a connection to `there` would come
/// from, or `None` if there is no way there. Connecting a UDP socket has the
/// system choose the address, and sends nothing.
fn own_address(there: SocketAddr) -> Option<IpAddr> {
    if there.is_ipv4() {
        return None;
    }
    let socket = UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect(there).ok()?;
    Some(socket.local_addr().ok()?.ip())
}

/// Whether two IPv6 addresses are in one home's network, as far as can be
/// told from them: a home is commonly given a /56, and its router divides it
/// between the wired, the wireless and the guests' network. One that was
/// given a /48 can have devices this does not find.
pub(crate) fn next_door(own: IpAddr, there: IpAddr) -> bool {
    match (own, there) {
        (IpAddr::V6(own), IpAddr::V6(there)) => own.to_bits() >> 72 == there.to_bits() >> 72,
        _ => false,
    }
}

/// The same TLS settings, but that nothing is kept of a connection once it
/// is over. rustls would keep what a server gives out for a quicker
/// handshake next time, with a copy of the server's certificates beside
/// each piece. Hostile servers were measured making it hold 25 MB that way,
/// for as long as the program runs, and they push out what it keeps for the
/// addresses the owner gave.
fn tls_keeping_nothing() -> Result<Arc<ClientConfig>, Error> {
    let mut config = ClientConfig::clone(&*tls_config()?);
    config.resumption = Resumption::disabled();
    Ok(Arc::new(config))
}

/// Makes one request, as [`request`](crate::request) does, to an address a
/// stranger chose. Refused with [`Error::NotPublic`], before anything is
/// connected to, unless the URL is `https` on port 443, its host is a name
/// that could be a public one, and every address the name gives is public.
///
/// Redirects are not followed, so an answer is always from the host asked:
/// the caller looks at its status. With no deadline in `limits` one is set
/// thirty seconds from now.
pub fn request_public(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    limits: &Limits,
) -> Result<Answer, Error> {
    request_within(method, url, headers, body, limits, &PUBLIC)
}

/// [`request_public`], for what is asked about spaces. It goes to the same
/// places, and its lookups of names are counted apart, up to
/// [`MAX_SPACE_LOOKUPS`]: names made to hang here cannot keep anyone from
/// signing in, nor the other way about.
pub fn request_for_spaces(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    limits: &Limits,
) -> Result<Answer, Error> {
    request_within(method, url, headers, body, limits, &FOR_SPACES)
}

/// [`request_public`], with what it reaches through given. The checks of
/// the URL are always made.
fn request_within(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    limits: &Limits,
    reach: &Reach,
) -> Result<Answer, Error> {
    let target = public_target(url)?;
    request_to(method, &target, headers, body, &held(limits), reach)
}

/// These limits, with a deadline if they had none.
fn held(limits: &Limits) -> Limits {
    Limits {
        deadline: limits.deadline.or_else(|| Some(Instant::now() + WHOLE)),
        ..*limits
    }
}

/// A URL taken apart, if it is one a stranger may name.
fn public_target(url: &str) -> Result<Target<'_>, Error> {
    if url.len() > MAX_URL {
        return Err(Error::Url);
    }
    let target = target(url).ok_or(Error::Url)?;
    // Anything else in a path would be written with `%`, and a fragment is
    // not for the server. A port is digits, though what reads numbers takes
    // a `+` before them.
    let authority = url.split('/').nth(2).unwrap_or_default();
    if authority.contains('+')
        || !target
            .path
            .bytes()
            .all(|b| b.is_ascii_graphic() && b != b'#')
    {
        return Err(Error::Url);
    }
    if !target.tls {
        return Err(Error::NotPublic("it is not https"));
    }
    if target.port != 443 {
        return Err(Error::NotPublic("its port is not 443"));
    }
    // A name of two parts or more whose last begins with a letter, which is
    // what a handle is too. It leaves out names of one part, which mean
    // something on a home network only, and every way of writing an IP
    // address: a system will read `127.1`, `2130706433` and `0x7f.1` as one.
    if Handle::new(target.host).is_err() {
        return Err(Error::NotPublic("its host is not a public name"));
    }
    let last = target.host.rsplit('.').next().unwrap_or_default();
    // Set aside for use that is not on the public internet. This only saves
    // a lookup, and keeps the names from being asked about: it is the
    // address that decides.
    if [
        "alt",
        "arpa",
        "example",
        "internal",
        "invalid",
        "local",
        "localhost",
        "onion",
        "test",
    ]
    .iter()
    .any(|set_aside| last.eq_ignore_ascii_case(set_aside))
    {
        return Err(Error::NotPublic("its host is not a public name"));
    }
    Ok(target)
}

/// Whether an address belongs to one machine that anyone on the internet
/// could reach. What is left out is IANA's registries of special-purpose
/// addresses, and for IPv4 multicast and what is reserved.
fn is_public(ip: IpAddr) -> bool {
    let v6 = match ip {
        IpAddr::V4(v4) => return is_public_v4(v4),
        IpAddr::V6(v6) => v6,
    };
    match v6.segments() {
        // An IPv4 address written as IPv6: mapped, or by the well-known
        // prefix for reaching IPv4 from a network with IPv6 only, where
        // every IPv4 host is found this way. Either goes to the address
        // inside.
        [0, 0, 0, 0, 0, 0xffff, high, low] | [0x64, 0xff9b, 0, 0, 0, 0, high, low] => {
            is_public_v4(Ipv4Addr::from_bits(u32::from(high) << 16 | u32::from(low)))
        }
        // 2001::/23, set aside for protocols: Teredo, which has an IPv4
        // address inside, benchmarking, ORCHID and others.
        [0x2001, 0..=0x01ff, ..] => false,
        // Documentation, in both its ranges.
        [0x2001, 0x0db8, ..] | [0x3fff, 0..=0x0fff, ..] => false,
        // 6to4, which has an IPv4 address inside, and is no longer used.
        [0x2002, ..] => false,
        // AS112, which answers for private addresses' names.
        [0x2620, 0x004f, 0x8000, ..] => false,
        // Everything given out to anyone so far is in 2000::/3. Outside it
        // are this machine, the local network, multicast and what is
        // reserved.
        [0x2000..=0x3fff, ..] => true,
        _ => false,
    }
}

/// [`is_public`] for IPv4.
fn is_public_v4(ip: Ipv4Addr) -> bool {
    !matches!(
        ip.octets(),
        // This network, private, this machine; then multicast, what is
        // reserved, and broadcast.
        [0 | 10 | 127 | 224..=255, ..]
            // Shared by a provider's customers.
            | [100, 64..=127, ..]
            // Link-local, where cloud providers keep a machine's settings.
            | [169, 254, ..]
            | [172, 16..=31, ..]
            | [192, 168, ..]
            // Protocols, and documentation.
            | [192, 0, 0 | 2, _]
            // AS112, AMT, the old 6to4 relays, and AS112 again.
            | [192, 31, 196, _]
            | [192, 52, 193, _]
            | [192, 88, 99, _]
            | [192, 175, 48, _]
            // Benchmarking.
            | [198, 18 | 19, ..]
            // Documentation.
            | [198, 51, 100, _]
            | [203, 0, 113, _]
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::client::WebPkiServerVerifier;
    use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
    use rustls::{HandshakeKind, RootCertStore, ServerConfig, ServerConnection, StreamOwned};
    use std::io::{self, Read, Write};
    use std::net::{Ipv6Addr, SocketAddr, TcpListener, TcpStream};
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread::sleep;

    /// The first and last addresses of every range left out of IPv4, and
    /// whether the ones just outside it, below and above, are public.
    const V4: &[(&str, &str, bool, bool)] = &[
        ("0.0.0.0", "0.255.255.255", false, true),
        ("10.0.0.0", "10.255.255.255", true, true),
        ("100.64.0.0", "100.127.255.255", true, true),
        ("127.0.0.0", "127.255.255.255", true, true),
        ("169.254.0.0", "169.254.255.255", true, true),
        ("172.16.0.0", "172.31.255.255", true, true),
        ("192.0.0.0", "192.0.0.255", true, true),
        ("192.0.2.0", "192.0.2.255", true, true),
        ("192.31.196.0", "192.31.196.255", true, true),
        ("192.52.193.0", "192.52.193.255", true, true),
        ("192.88.99.0", "192.88.99.255", true, true),
        ("192.168.0.0", "192.168.255.255", true, true),
        ("192.175.48.0", "192.175.48.255", true, true),
        ("198.18.0.0", "198.19.255.255", true, true),
        ("198.51.100.0", "198.51.100.255", true, true),
        ("203.0.113.0", "203.0.113.255", true, true),
        ("224.0.0.0", "239.255.255.255", true, false),
        ("240.0.0.0", "255.255.255.255", false, false),
    ];

    /// The same for IPv6.
    const V6: &[(&str, &str, bool, bool)] = &[
        ("::", "1fff:ffff:ffff:ffff:ffff:ffff:ffff:ffff", false, true),
        (
            "2001::",
            "2001:1ff:ffff:ffff:ffff:ffff:ffff:ffff",
            true,
            true,
        ),
        (
            "2001:db8::",
            "2001:db8:ffff:ffff:ffff:ffff:ffff:ffff",
            true,
            true,
        ),
        (
            "2002::",
            "2002:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
            true,
            true,
        ),
        (
            "2620:4f:8000::",
            "2620:4f:8000:ffff:ffff:ffff:ffff:ffff",
            true,
            true,
        ),
        (
            "3fff::",
            "3fff:fff:ffff:ffff:ffff:ffff:ffff:ffff",
            true,
            true,
        ),
        (
            "4000::",
            "ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
            true,
            false,
        ),
    ];

    #[test]
    fn every_ipv4_range_set_aside_is_refused_from_its_first_address_to_its_last() {
        for (first, last, below, above) in V4 {
            let first: Ipv4Addr = first.parse().unwrap();
            let last: Ipv4Addr = last.parse().unwrap();
            let middle =
                Ipv4Addr::from_bits(first.to_bits() + (last.to_bits() - first.to_bits()) / 2);
            for ip in [first, middle, last] {
                assert!(!is_public(ip.into()), "{ip}");
                // And written as IPv6, in both the ways that reach it.
                let [a, b, c, d] = ip.octets().map(u16::from);
                let (high, low) = (a << 8 | b, c << 8 | d);
                for v6 in [
                    ip.to_ipv6_mapped(),
                    Ipv6Addr::new(0x64, 0xff9b, 0, 0, 0, 0, high, low),
                ] {
                    assert!(!is_public(v6.into()), "{v6}");
                }
            }
            if let Some(ip) = first.to_bits().checked_sub(1) {
                assert_eq!(
                    is_public(Ipv4Addr::from_bits(ip).into()),
                    *below,
                    "below {first}"
                );
            }
            if let Some(ip) = last.to_bits().checked_add(1) {
                assert_eq!(
                    is_public(Ipv4Addr::from_bits(ip).into()),
                    *above,
                    "above {last}"
                );
            }
        }
    }

    #[test]
    fn every_ipv6_range_set_aside_is_refused_from_its_first_address_to_its_last() {
        for (first, last, below, above) in V6 {
            let first: Ipv6Addr = first.parse().unwrap();
            let last: Ipv6Addr = last.parse().unwrap();
            for ip in [first, last] {
                assert!(!is_public(ip.into()), "{ip}");
            }
            if let Some(ip) = first.to_bits().checked_sub(1) {
                assert_eq!(
                    is_public(Ipv6Addr::from_bits(ip).into()),
                    *below,
                    "below {first}"
                );
            }
            if let Some(ip) = last.to_bits().checked_add(1) {
                assert_eq!(
                    is_public(Ipv6Addr::from_bits(ip).into()),
                    *above,
                    "above {last}"
                );
            }
        }
    }

    #[test]
    fn named_ipv6_addresses_are_refused_and_public_ones_are_not() {
        for ip in [
            "::1",
            "::",
            // An IPv4 address in the forms that nothing should use.
            "::8.8.8.8",
            "::ffff:0:8.8.8.8",
            // The prefixes beside the well-known one for reaching IPv4.
            "64:ff9b:0:0:0:1:808:808",
            "64:ff9b:1::808:808",
            "100::1",
            // Teredo and 6to4, whatever address is inside.
            "2001:0:808:808::1",
            "2002:808:808::1",
            // AS112, ORCHID, benchmarking.
            "2001:4:112::1",
            "2001:20::1",
            "2001:2::1",
            "5f00::1",
            "fc00::1",
            "fd12:3456:789a::1",
            "fe80::1",
            "fec0::1",
            "ff02::1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "2001:4860:4860::8888",
            "2606:4700:4700::1111",
            "2a00:1450:4009:81f::200e",
            "2400:cb00:2048:1::6814:155",
            "::ffff:8.8.8.8",
            "64:ff9b::8.8.8.8",
            "1.1.1.1",
            "8.8.8.8",
        ] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn a_url_that_no_public_client_has_is_refused_before_any_lookup() {
        static LOOKED: AtomicUsize = AtomicUsize::new(0);
        fn looked(_: &str, _: u16) -> io::Result<Vec<SocketAddr>> {
            LOOKED.fetch_add(1, Ordering::SeqCst);
            Ok(Vec::new())
        }
        let reach = Reach {
            lookup: looked,
            ..PUBLIC
        };
        let ask = |url: &str| request_within("GET", url, &[], &[], &Limits::default(), &reach);
        for url in [
            "http://client.example.com/",
            "http://client.example.com:443/",
            "https://client.example.com:8443/",
            "https://client.example.com:80/",
            "https://127.0.0.1/",
            "https://8.8.8.8/",
            // Other ways of writing an address, which some systems read.
            "https://127.1/",
            "https://2130706433/",
            "https://0x7f000001/",
            "https://0x7f.0.0.0x1/",
            "https://0177.0.0.1/",
            "https://127.0.0.1./",
            "https://localhost/",
            "https://LOCALHOST/",
            "https://localhost./",
            "https://router/",
            "https://a.localhost/",
            "https://printer.local/",
            "https://printer.LOCAL/",
            "https://metadata.google.internal/",
            "https://a.test/",
            "https://a.example/",
            "https://a.invalid/",
            "https://a.onion/",
            "https://a.alt/",
            "https://nas.home.arpa/",
            "https://client.example.com./",
            "https://client..example.com/",
            "https://.example.com/",
            "https://-client.example.com/",
        ] {
            assert!(matches!(ask(url), Err(Error::NotPublic(_))), "{url}");
        }
        let long = format!("https://client.example.com/{}", "a".repeat(MAX_URL));
        for url in [
            "ftp://client.example.com/",
            "https://[::1]/",
            "https://user@client.example.com/",
            "https://client.example.com\\@127.0.0.1/",
            "https://client.example.com?x=/",
            "https://client.example.com/#x",
            "https://client.example.com/\u{e9}",
            "https://client.example.com/a b",
            "https://client.example.com:/",
            "https://client.example.com:+443/",
            "client.example.com",
            "",
            &long,
        ] {
            assert!(matches!(ask(url), Err(Error::Url)), "{url}");
        }
        assert_eq!(LOOKED.load(Ordering::SeqCst), 0);
        // The control: a good one is looked up.
        let good = ask("https://client.example.com:443/a?b=c%20d");
        assert!(matches!(good, Err(Error::Connect(_))), "{good:?}");
        assert_eq!(LOOKED.load(Ordering::SeqCst), 1);
    }

    /// Only the authority made for these tests.
    fn test_roots() -> Arc<RootCertStore> {
        let mut roots = RootCertStore::empty();
        roots
            .add(CertificateDer::from(
                &include_bytes!("../tests/tls/authority.der")[..],
            ))
            .unwrap();
        Arc::new(roots)
    }

    /// Settings that trust [`test_roots`].
    fn test_tls() -> Result<Arc<ClientConfig>, Error> {
        let config =
            ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_root_certificates(test_roots())
                .with_no_client_auth();
        Ok(Arc::new(config))
    }

    /// Stands in for the name servers: `p1234.example.com` is port 1234 of
    /// this machine.
    fn this_machine(host: &str, _: u16) -> io::Result<Vec<SocketAddr>> {
        let port = host.split('.').next().unwrap();
        let port = port.strip_prefix('p').unwrap().parse().unwrap();
        Ok(vec![SocketAddr::from(([127, 0, 0, 1], port))])
    }

    fn public_or_this_machine(ip: IpAddr) -> bool {
        ip.is_loopback() || is_public(ip)
    }

    /// As [`PUBLIC`], for servers on this machine. Each has its own count of
    /// lookups: with one for all, enough tests side by side on a slow
    /// machine could hold every place, and the next be refused.
    fn test_reach() -> Reach {
        Reach {
            lookup: this_machine,
            lookups: Box::leak(Box::new(Lookups::up_to(MAX_LOOKUPS))),
            allowed: Some(public_or_this_machine),
            own: |_| None,
            tls: test_tls,
        }
    }

    fn within(millis: u64) -> Limits {
        Limits {
            deadline: Some(Instant::now() + Duration::from_millis(millis)),
            ..Limits::default()
        }
    }

    fn listener() -> (TcpListener, String) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "https://p{}.example.com/client.json",
            listener.local_addr().unwrap().port()
        );
        (listener, url)
    }

    /// The settings of a server for `*.example.com`.
    fn server_tls() -> Arc<ServerConfig> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(
                    &include_bytes!("../tests/tls/server.der")[..],
                )],
                PrivatePkcs8KeyDer::from(&include_bytes!("../tests/tls/server.key.der")[..]).into(),
            )
            .unwrap();
        Arc::new(config)
    }

    /// The server's side of a connection.
    type Accepted = StreamOwned<ServerConnection, TcpStream>;

    /// A connection accepted, its handshake still to come.
    fn accept_tls(listener: &TcpListener, settings: Arc<ServerConfig>) -> Accepted {
        let (stream, _) = listener.accept().unwrap();
        StreamOwned::new(ServerConnection::new(settings).unwrap(), stream)
    }

    /// A connection accepted, and its request's head read.
    fn accept(listener: &TcpListener) -> (Accepted, String) {
        accept_with(listener, server_tls())
    }

    /// [`accept`], with settings that last from one connection to the next.
    fn accept_with(listener: &TcpListener, settings: Arc<ServerConfig>) -> (Accepted, String) {
        let mut stream = accept_tls(listener, settings);
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            stream.read_exact(&mut byte).unwrap();
            head.extend_from_slice(&byte);
        }
        (stream, String::from_utf8(head).unwrap())
    }

    /// Answers one request with this among its headers, and gives what the clock is
    /// thought to be after that.
    fn answered(headers: &str, reach: &Reach) -> Option<crate::clock::Wrong> {
        let (listener, url) = listener();
        let answer = format!("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n{headers}\r\n\r\n");
        let serving = std::thread::spawn(move || {
            let (mut stream, _) = accept(&listener);
            stream.write_all(answer.as_bytes()).unwrap();
            stream.conn.send_close_notify();
            stream.flush().unwrap();
        });
        let target = target(&url).unwrap();
        request_to("GET", &target, &[], &[], &within(20_000), reach).unwrap();
        serving.join().unwrap();
        crate::clock::wrong()
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_time_is_learned_from_whoever_the_owner_named() {
        let then = "Date: Thu, 01 Jan 2026 00:00:00 GMT";
        let named = Reach {
            allowed: None,
            ..test_reach()
        };
        // Whoever a stranger named is not believed, nor is an answer out of a cache.
        assert_eq!(answered(then, &test_reach()), None);
        assert_eq!(answered(&format!("{then}\r\nAge: 9"), &named), None);
        assert_eq!(answered("Server: nobody", &named), None);
        let wrong = answered(then, &named).unwrap();
        assert!(
            wrong.ahead && wrong.says.ends_with(".example.com"),
            "{wrong:?}"
        );
        assert!(wrong.by > Duration::from_secs(300 * 86_400), "{wrong:?}");
        // The next answer counts, whatever the one before said.
        let wrong = answered("Date: Fri, 01 Jan 2100 00:00:00 GMT", &named).unwrap();
        assert!(!wrong.ahead, "{wrong:?}");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let mut date = b"Date: ".to_vec();
        solarpds_http::http_date(now.as_secs(), &mut date);
        assert_eq!(answered(std::str::from_utf8(&date).unwrap(), &named), None);
    }

    /// Whether anything has connected.
    fn reached(listener: &TcpListener) -> bool {
        listener.set_nonblocking(true).unwrap();
        listener.accept().is_ok()
    }

    #[test]
    fn a_public_client_is_asked_over_tls_by_its_name() {
        let (listener, url) = listener();
        let host = url["https://".len()..]
            .split('/')
            .next()
            .unwrap()
            .to_owned();
        let server = std::thread::spawn(move || {
            let (mut stream, head) = accept(&listener);
            stream
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}")
                .unwrap();
            head
        });
        let headers = [("accept", "application/json")];
        let answer =
            request_within("GET", &url, &headers, &[], &within(20_000), &test_reach()).unwrap();
        assert_eq!((answer.status, answer.body.as_slice()), (200, &b"{}"[..]));
        let head = server.join().unwrap();
        assert!(head.starts_with("GET /client.json HTTP/1.1\r\n"), "{head}");
        assert!(head.contains(&format!("\r\nhost: {host}\r\n")), "{head}");
        assert!(head.contains("\r\naccept: application/json\r\n"), "{head}");
    }

    #[test]
    fn as_shipped_this_machine_is_refused_though_a_public_name_leads_to_it() {
        let (listener, url) = listener();
        let reach = Reach {
            lookup: this_machine,
            tls: test_tls,
            ..PUBLIC
        };
        let got = request_within("GET", &url, &[], &[], &within(20_000), &reach);
        assert!(matches!(got, Err(Error::NotPublic(_))), "{got:?}");
        assert!(!reached(&listener));
    }

    #[test]
    fn one_private_address_among_public_ones_refuses_the_name() {
        static PORT: AtomicUsize = AtomicUsize::new(0);
        fn several(_: &str, _: u16) -> io::Result<Vec<SocketAddr>> {
            let port = PORT.load(Ordering::SeqCst) as u16;
            Ok(vec![
                // This machine stands for a public address here.
                SocketAddr::from(([127, 0, 0, 1], port)),
                SocketAddr::from(([1, 1, 1, 1], 443)),
                SocketAddr::from(([192, 168, 1, 1], 443)),
            ])
        }
        let (listener, url) = listener();
        PORT.store(
            usize::from(listener.local_addr().unwrap().port()),
            Ordering::SeqCst,
        );
        let reach = Reach {
            lookup: several,
            ..test_reach()
        };
        let got = request_within("GET", &url, &[], &[], &within(20_000), &reach);
        assert!(matches!(got, Err(Error::NotPublic(_))), "{got:?}");
        assert!(!reached(&listener));
    }

    #[test]
    fn two_addresses_are_next_door_if_their_first_56_bits_are_the_same() {
        let ip = |text: &str| text.parse::<IpAddr>().unwrap();
        let own = ip("2a00:1450:4009:8100::1");
        for there in [
            "2a00:1450:4009:8100::1",
            "2a00:1450:4009:8100:ffff:ffff:ffff:ffff",
            "2a00:1450:4009:81ff::1",
        ] {
            assert!(next_door(own, ip(there)), "{there}");
        }
        for there in [
            "2a00:1450:4009:80ff::1",
            "2a00:1450:4009:8200::1",
            "2a00:1450:400a:8100::1",
            "8.8.8.8",
        ] {
            assert!(!next_door(own, ip(there)), "{there}");
        }
        assert!(!next_door(ip("192.0.2.1"), ip("192.0.2.1")));
    }

    #[test]
    fn this_machines_own_address_is_the_one_a_connection_would_come_from() {
        assert_eq!(own_address(([127, 0, 0, 1], 443).into()), None);
        // Where there is no IPv6 at all there is no way there either.
        let itself = own_address((Ipv6Addr::LOCALHOST, 443).into());
        assert!(itself.is_none_or(|own| own == Ipv6Addr::LOCALHOST));
    }

    #[test]
    fn an_address_next_door_is_left_out_and_a_name_with_no_other_is_refused() {
        static PORT: AtomicUsize = AtomicUsize::new(0);
        const NEXT_DOOR: Ipv6Addr = Ipv6Addr::new(0x2a00, 0x1450, 0x4009, 0x8101, 0, 0, 0, 1);
        fn there(_: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
            Ok(vec![(NEXT_DOOR, port).into()])
        }
        fn both(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
            let mut all = there(host, port)?;
            all.extend(this_machine(
                host,
                PORT.load(Ordering::SeqCst).try_into().unwrap(),
            )?);
            Ok(all)
        }
        fn own(there: SocketAddr) -> Option<IpAddr> {
            there
                .is_ipv6()
                .then(|| "2a00:1450:4009:8100::1".parse().unwrap())
        }
        let (listener, url) = listener();
        PORT.store(
            listener.local_addr().unwrap().port().into(),
            Ordering::SeqCst,
        );
        let reach = Reach {
            lookup: there,
            own,
            ..test_reach()
        };
        let got = request_within("GET", &url, &[], &[], &within(5_000), &reach);
        assert!(matches!(got, Err(Error::NotPublic(_))), "{got:?}");
        let reach = Reach {
            lookup: both,
            ..reach
        };
        serve_once(listener);
        let answer = request_within("GET", &url, &[], &[], &within(20_000), &reach).unwrap();
        assert_eq!(answer.status, 204);
        // Where the other refuses, somebody may be there at the one that was left out.
        let nobody_else = "https://p1.example.com/";
        let got = request_within("GET", nobody_else, &[], &[], &within(20_000), &reach);
        assert!(
            matches!(&got, Err(e @ Error::Connect(_)) if !e.is_nobody()),
            "{got:?}"
        );
    }

    #[test]
    fn the_name_is_looked_up_once_and_the_address_checked_is_the_one_connected_to() {
        static LOOKED: AtomicUsize = AtomicUsize::new(0);
        // A name that gives a public address when it is checked, and this
        // machine from then on. The public one refuses at once, being this
        // machine under an address nothing listens at.
        fn changes(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
            match LOOKED.fetch_add(1, Ordering::SeqCst) {
                0 => Ok(vec![SocketAddr::from(([127, 0, 0, 2], 1))]),
                _ => this_machine(host, port),
            }
        }
        let (listener, url) = listener();
        let reach = Reach {
            lookup: changes,
            ..test_reach()
        };
        let got = request_within("GET", &url, &[], &[], &within(5_000), &reach);
        assert!(matches!(got, Err(Error::Connect(_))), "{got:?}");
        assert_eq!(LOOKED.load(Ordering::SeqCst), 1);
        assert!(!reached(&listener));
    }

    /// Answers one request with 204.
    fn serve_once(listener: TcpListener) {
        std::thread::spawn(move || {
            let (mut stream, _) = accept(&listener);
            stream
                .write_all(b"HTTP/1.1 204 No Content\r\n\r\n")
                .unwrap();
        });
    }

    #[test]
    fn names_that_hang_for_spaces_leave_signing_in_its_lookups() {
        fn hangs(_: &str, _: u16) -> io::Result<Vec<SocketAddr>> {
            std::thread::sleep(Duration::from_secs(3));
            Ok(Vec::new())
        }
        fn none(_: &str, _: u16) -> io::Result<Vec<SocketAddr>> {
            Ok(Vec::new())
        }
        let url = "https://a.example.com/";
        let kind = |lookup, reach: &Reach, millis| {
            let reach = Reach { lookup, ..*reach };
            match request_within("GET", url, &[], &[], &within(millis), &reach) {
                Err(Error::Connect(e)) => e.kind(),
                got => panic!("{got:?}"),
            }
        };
        let began = Instant::now();
        for _ in 0..MAX_SPACE_LOOKUPS {
            assert_eq!(kind(hangs, &FOR_SPACES, 10), io::ErrorKind::TimedOut);
        }
        assert_eq!(kind(none, &PUBLIC, 60_000), io::ErrorKind::NotFound);
        // On a machine so slow that the first has ended there is room again.
        let full = kind(none, &FOR_SPACES, 60_000);
        if began.elapsed() < Duration::from_secs(3) {
            assert_eq!(full, io::ErrorKind::ResourceBusy);
        }
    }

    #[test]
    fn where_ipv6_leads_nowhere_ipv4_is_still_tried() {
        fn many(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
            // Nothing listens at the first four.
            let mut all = vec![SocketAddr::from((Ipv6Addr::LOCALHOST, 1)); 4];
            all.extend(this_machine(host, port)?);
            Ok(all)
        }
        let (listener, url) = listener();
        serve_once(listener);
        let reach = Reach {
            lookup: many,
            ..test_reach()
        };
        let answer = request_within("GET", &url, &[], &[], &within(20_000), &reach).unwrap();
        assert_eq!(answer.status, 204);
    }

    #[test]
    fn a_name_with_many_addresses_has_two_of_a_kind_tried() {
        fn many(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
            let mut all = vec![SocketAddr::from(([127, 0, 0, 1], 1)); 2];
            all.extend(this_machine(host, port)?);
            Ok(all)
        }
        let (listener, url) = listener();
        let reach = Reach {
            lookup: many,
            ..test_reach()
        };
        let got = request_within("GET", &url, &[], &[], &within(20_000), &reach);
        assert!(matches!(got, Err(Error::Connect(_))), "{got:?}");
        assert!(!reached(&listener));
    }

    #[test]
    fn an_address_that_says_nothing_leaves_time_for_the_next() {
        static SILENT: AtomicUsize = AtomicUsize::new(0);
        fn silent_first(host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
            let silent = SILENT.load(Ordering::SeqCst) as u16;
            let mut all = vec![SocketAddr::from(([127, 0, 0, 1], silent))];
            all.extend(this_machine(host, port)?);
            Ok(all)
        }
        // A listener that takes one connection to wait and has it. The
        // system says nothing to the next.
        let socket =
            socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
        let any = SocketAddr::from(([127, 0, 0, 1], 0));
        socket.bind(&any.into()).unwrap();
        socket.listen(0).unwrap();
        let silent = socket.local_addr().unwrap().as_socket().unwrap();
        let mut held = Vec::new();
        while let Ok(stream) = TcpStream::connect_timeout(&silent, Duration::from_millis(200)) {
            held.push(stream);
            assert!(held.len() < 16, "the listener's queue never fills here");
        }
        SILENT.store(usize::from(silent.port()), Ordering::SeqCst);
        let (listener, url) = listener();
        serve_once(listener);
        let reach = Reach {
            lookup: silent_first,
            ..test_reach()
        };
        let answer = request_within("GET", &url, &[], &[], &within(4_000), &reach).unwrap();
        assert_eq!(answer.status, 204);
    }

    #[test]
    fn a_redirect_is_the_answer_and_is_not_followed() {
        let (listener, url) = listener();
        let (elsewhere, other) = self::listener();
        let location = other.clone();
        let server = std::thread::spawn(move || {
            for status in ["301 Moved", "302 Found", "303 See Other", "307 T", "308 P"] {
                let (mut stream, _) = accept(&listener);
                let answer = format!(
                    "HTTP/1.1 {status}\r\nlocation: {location}\r\ncontent-length: 0\r\n\r\n"
                );
                stream.write_all(answer.as_bytes()).unwrap();
            }
            listener
        });
        for status in [301, 302, 303, 307, 308] {
            let answer =
                request_within("GET", &url, &[], &[], &within(20_000), &test_reach()).unwrap();
            assert_eq!(answer.status, status);
            assert_eq!(answer.header("location"), Some(other.as_str()));
        }
        assert!(!reached(&server.join().unwrap()));
        assert!(!reached(&elsewhere));
    }

    #[test]
    fn what_a_server_gives_out_for_next_time_is_not_kept() {
        /// The settings as shipped, but for whom they trust.
        fn shipped() -> Result<Arc<ClientConfig>, Error> {
            // One for both requests, as a session is only taken up again by
            // whoever checked the server's certificate the first time.
            static CHECK: OnceLock<Arc<WebPkiServerVerifier>> = OnceLock::new();
            let check = CHECK.get_or_init(|| {
                let provider = Arc::new(rustls::crypto::ring::default_provider());
                WebPkiServerVerifier::builder_with_provider(test_roots(), provider)
                    .build()
                    .unwrap()
            });
            let mut config = ClientConfig::clone(&*(PUBLIC.tls)()?);
            config
                .dangerous()
                .set_certificate_verifier(check.clone() as Arc<_>);
            Ok(Arc::new(config))
        }
        let (listener, url) = listener();
        let server = std::thread::spawn(move || {
            // These remember a session, and say how to take it up again.
            let settings = server_tls();
            [(); 2].map(|()| {
                let (mut stream, _) = accept_with(&listener, settings.clone());
                stream
                    .write_all(b"HTTP/1.1 204 No Content\r\n\r\n")
                    .unwrap();
                stream.conn.handshake_kind()
            })
        });
        let reach = Reach {
            tls: shipped,
            ..test_reach()
        };
        for _ in 0..2 {
            let answer = request_within("GET", &url, &[], &[], &within(20_000), &reach).unwrap();
            assert_eq!(answer.status, 204);
        }
        assert_eq!(server.join().unwrap(), [Some(HandshakeKind::Full); 2]);
    }

    #[test]
    fn a_certificate_from_anyone_else_or_for_another_name_is_refused() {
        let ask = |url: &str, listener: TcpListener, reach: &Reach| {
            std::thread::spawn(move || {
                // The handshake is taken as far as the other side lets it.
                let _ = accept_tls(&listener, server_tls()).read(&mut [0]);
            });
            request_within("GET", url, &[], &[], &within(20_000), reach)
        };
        let (one, url) = listener();
        let mozilla = Reach {
            tls: PUBLIC.tls,
            ..test_reach()
        };
        let got = ask(&url, one, &mozilla);
        assert!(
            matches!(&got, Err(Error::Connect(e)) if e.kind() == io::ErrorKind::InvalidData),
            "{got:?}"
        );
        let (two, url) = listener();
        let got = ask(&url.replace(".com", ".net"), two, &test_reach());
        assert!(
            matches!(&got, Err(Error::Connect(e)) if e.kind() == io::ErrorKind::InvalidData),
            "{got:?}"
        );
    }

    /// Asks a server that never finishes, and checks that it is given up on
    /// at the deadline, not much later and not before.
    fn given_up_on(serve: fn(TcpListener)) -> Error {
        let (listener, url) = listener();
        std::thread::spawn(move || serve(listener));
        let began = Instant::now();
        let got = request_within("GET", &url, &[], &[], &within(1_000), &test_reach());
        let took = began.elapsed();
        assert!(took >= Duration::from_millis(900), "{took:?}: {got:?}");
        assert!(took < Duration::from_secs(10), "{took:?}: {got:?}");
        got.unwrap_err()
    }

    #[test]
    fn a_handshake_that_never_ends_is_given_up_on_at_the_deadline() {
        // Silence.
        let e = given_up_on(|listener| {
            let _held = listener.accept().unwrap();
            sleep(Duration::from_secs(15));
        });
        assert!(
            matches!(&e, Error::Connect(e) if e.kind() == io::ErrorKind::TimedOut),
            "{e:?}"
        );
        // The start of a long record, then a byte of it now and then.
        let e = given_up_on(|listener| {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .write_all(&[22, 3, 3, 0x3f, 0xff, 2, 0, 0x3f, 0xfb])
                .unwrap();
            while stream.write_all(&[0]).is_ok() {
                sleep(Duration::from_millis(50));
            }
        });
        assert!(
            matches!(&e, Error::Connect(e) if e.kind() == io::ErrorKind::TimedOut),
            "{e:?}"
        );
    }

    #[test]
    fn a_body_that_comes_a_byte_at_a_time_is_given_up_on_at_the_deadline() {
        let e = given_up_on(|listener| {
            let (mut stream, _) = accept(&listener);
            stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
            while stream.write_all(b"a").is_ok() {
                sleep(Duration::from_millis(50));
            }
        });
        assert!(
            matches!(&e, Error::Io(e) if e.kind() == io::ErrorKind::TimedOut),
            "{e:?}"
        );
    }

    #[test]
    fn a_name_that_takes_too_long_to_look_up_is_given_up_on_at_the_deadline() {
        fn slow(_: &str, _: u16) -> io::Result<Vec<SocketAddr>> {
            sleep(Duration::from_secs(12));
            Ok(Vec::new())
        }
        let reach = Reach {
            lookup: slow,
            ..test_reach()
        };
        let began = Instant::now();
        let url = "https://client.example.com/";
        let got = request_within("GET", url, &[], &[], &within(300), &reach);
        assert!(began.elapsed() < Duration::from_secs(10));
        assert!(
            matches!(&got, Err(Error::Connect(e)) if e.kind() == io::ErrorKind::TimedOut),
            "{got:?}"
        );
    }

    #[test]
    fn a_request_with_no_deadline_is_given_one() {
        let held = held(&Limits::default()).deadline.unwrap();
        assert!(held > Instant::now());
        assert!(held <= Instant::now() + WHOLE);
        let own = Instant::now() + Duration::from_secs(3);
        let limits = Limits {
            deadline: Some(own),
            ..Limits::default()
        };
        assert_eq!(super::held(&limits).deadline, Some(own));
    }
}
