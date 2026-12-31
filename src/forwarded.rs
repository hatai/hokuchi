use crate::{
    AddressRange, Headers, Remote, Request,
    headers::{is_name, trim},
    http1::is_authority,
};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// An entry of `Forwarded` with more parameters is not valid, because the search for repeated names gets slow.
/// RFC 7239 defines four.
const MAX_PARAMETERS: usize = 16;

/// The proxies in front of the server, for [`AppOptions`](crate::AppOptions). Their headers tell who the
/// client is, and [`Request::client_ip`] and [`Request::is_https`] then use them.
///
/// Every client can send these headers too, so hokuchi reads them only from the addresses in `ranges`.
/// Behind several proxies, list all of them. hokuchi then goes from the last proxy to the first one, and the
/// first address that is not in the list is the client. What that client wrote into the header itself has
/// no effect.
///
/// ```
/// use hokuchi::{App, AppOptions, Method, ProxyHeaders, Remote, Request, TrustedProxies};
/// use hokuchi_runtime::block_on;
///
/// let mut app = App::with_options(AppOptions {
///     trusted_proxies: Some(TrustedProxies {
///         ranges: vec!["10.0.0.0/8".parse()?],
///         unix: false,
///         headers: ProxyHeaders::XForwarded { proto: true, host: false },
///     }),
///     ..AppOptions::default()
/// });
/// app.get("/", async |c| c.text(format!("{:?}", c.request().client_ip())));
///
/// let mut request = Request::new(Method::Get, "/")?;
/// request.remote = Some(Remote::Tcp("10.0.0.1:50000".parse()?));
/// // The client sent the first address, and the proxy added the second one.
/// request.headers.append("x-forwarded-for", "127.0.0.1, 192.0.2.7")?;
/// let response = block_on(app.request(request))?;
/// assert_eq!(response.body, b"Some(192.0.2.7)");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrustedProxies {
    /// The addresses of the proxies. A client with such an address can pretend to be any other one, so do not
    /// list a network that also has clients.
    pub ranges: Vec<AddressRange>,
    /// Whether to trust every program that connects to the Unix socket of the server.
    pub unix: bool,
    /// The headers that the proxies write.
    pub headers: ProxyHeaders,
}

/// The headers that the [`TrustedProxies`] write.
///
/// Most proxies write only some of them, and pass on the others as the client sent them. So choose only what
/// your proxies replace, remove, or add to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProxyHeaders {
    /// The header `Forwarded` of RFC 7239, with the address, the protocol and the host.
    Forwarded,
    /// The header `X-Forwarded-For` with the address, and others if you choose them. hokuchi uses the last
    /// value of these, which the proxy next to the server wrote.
    XForwarded {
        /// Whether `X-Forwarded-Proto` has the protocol, such as `https`.
        proto: bool,
        /// Whether `X-Forwarded-Host` has the host. It replaces the header `host` of the request, so
        /// [`App::host`](crate::App::host) and [`AppOptions::allowed_hosts`](crate::AppOptions::allowed_hosts)
        /// use it too.
        host: bool,
    },
}

/// What the trusted proxies say about a client.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Origin {
    /// `None` if a proxy does not know the address, or wrote it in a wrong way.
    pub(crate) client: Option<IpAddr>,
    pub(crate) is_https: bool,
}

/// What one proxy says about the connection that it got.
#[derive(Default)]
struct Hop {
    origin: Origin,
    host: Option<Vec<u8>>,
}

impl TrustedProxies {
    /// Replaces the header `host`, and stores the rest for [`Request::client_ip`] and [`Request::is_https`].
    /// Returns `false` if it has to read a `Forwarded` that is not valid, and for a host that the server would also refuse in
    /// the header `host`.
    #[must_use]
    pub(crate) fn apply(&self, request: &mut Request) -> bool {
        let (peer, is_trusted) = match request.remote {
            Some(Remote::Tcp(address)) => {
                let peer = Some(address.ip().to_canonical());
                (peer, self.trusts(peer))
            }
            Some(Remote::Unix) => (None, self.unix),
            None => return true,
        };
        if !is_trusted {
            return true;
        }
        let hop = match self.headers {
            ProxyHeaders::Forwarded => match self.read_forwarded(&request.headers, peer) {
                Some(hop) => hop,
                None => return false,
            },
            ProxyHeaders::XForwarded { proto, host } => {
                let last = |name| last_value(&request.headers, name);
                let proto = proto.then(|| last("x-forwarded-proto")).flatten();
                let host = host.then(|| last("x-forwarded-host")).flatten();
                Hop {
                    origin: Origin {
                        client: self.read_x_forwarded_for(&request.headers, peer),
                        is_https: proto.is_some_and(is_https),
                    },
                    host: host.map(<[u8]>::to_vec),
                }
            }
        };
        if let Some(host) = hop.host {
            if !host.is_empty() && !is_authority(&host) {
                return false;
            }
            let result = request.headers.set("host", host);
            result.expect("a part of a valid value");
        }
        request.origin = Some(hop.origin);
        true
    }

    /// An address that a proxy does not know is not trusted.
    fn trusts(&self, client: Option<IpAddr>) -> bool {
        let mut ranges = self.ranges.iter();
        client.is_some_and(|client| ranges.any(|range| range.contains(client)))
    }

    fn read_x_forwarded_for(&self, headers: &Headers, peer: Option<IpAddr>) -> Option<IpAddr> {
        let mut client = peer;
        let lines: Vec<_> = headers.get_all("x-forwarded-for").collect();
        let entries = lines.iter().rev().flat_map(|line| entries_from_end(line));
        for entry in entries {
            client = parse_address(entry);
            if !self.trusts(client) {
                break;
            }
        }
        client
    }

    /// Returns `None` for a line that is not valid, because a quote of the client could hide what the proxy
    /// added to the same line.
    fn read_forwarded(&self, headers: &Headers, peer: Option<IpAddr>) -> Option<Hop> {
        let mut last = Hop::default();
        last.origin.client = peer;
        let lines: Vec<_> = headers.get_all("forwarded").collect();
        for line in lines.into_iter().rev() {
            for hop in parse_forwarded(line)?.into_iter().rev() {
                last = hop;
                if !self.trusts(last.origin.client) {
                    return Some(last);
                }
            }
        }
        Some(last)
    }
}

/// Returns the entries of a list from the last one to the first one, without the empty ones.
fn entries_from_end(line: &[u8]) -> impl Iterator<Item = &[u8]> {
    let entries = line.rsplit(|byte| *byte == b',').map(trim);
    entries.filter(|entry| !entry.is_empty())
}

fn last_value<'a>(headers: &'a Headers, name: &str) -> Option<&'a [u8]> {
    entries_from_end(headers.get_all(name).last()?).next()
}

/// Some proxies write `wss` for a WebSocket.
fn is_https(proto: &[u8]) -> bool {
    proto.eq_ignore_ascii_case(b"https") || proto.eq_ignore_ascii_case(b"wss")
}

/// Reads an address with or without a port. An IPv6 address with a port must have brackets.
fn parse_address(text: &[u8]) -> Option<IpAddr> {
    let text = str::from_utf8(text).ok()?;
    let address: IpAddr = if let Some(rest) = text.strip_prefix('[') {
        let (address, port) = rest.split_once(']')?;
        if !is_port(port) {
            return None;
        }
        address.parse::<Ipv6Addr>().ok()?.into()
    } else {
        let (address, port) = text.split_at(text.find(':').unwrap_or(text.len()));
        if is_port(port) {
            address.parse::<Ipv4Addr>().ok()?.into()
        } else {
            text.parse::<Ipv6Addr>().ok()?.into()
        }
    };
    Some(address.to_canonical())
}

/// Returns whether the text is empty, or a colon and digits.
fn is_port(text: &str) -> bool {
    let digits = text.strip_prefix(':');
    text.is_empty() || digits.is_some_and(|digits| digits.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Reads a line such as `for=192.0.2.7;proto=https, for="[2001:db8::1]:80"`, or returns `None` if it is
/// not valid.
fn parse_forwarded(line: &[u8]) -> Option<Vec<Hop>> {
    let mut hops = Vec::new();
    let mut rest = trim(line);
    while !rest.is_empty() {
        let mut names: Vec<&[u8]> = Vec::new();
        let mut hop = Hop::default();
        loop {
            // A list can have empty entries, and an entry can end with a `;`.
            if !matches!(rest.first(), None | Some(b',' | b';')) {
                let equals = rest.iter().position(|byte| *byte == b'=')?;
                let name = &rest[..equals];
                let is_known = |known: &&[u8]| known.eq_ignore_ascii_case(name);
                let is_full = names.len() == MAX_PARAMETERS;
                if is_full || !is_name(name) || names.iter().any(is_known) {
                    return None;
                }
                names.push(name);
                let value;
                (value, rest) = take_value(&rest[equals + 1..])?;
                match name.to_ascii_lowercase().as_slice() {
                    b"for" => hop.origin.client = parse_address(&value),
                    b"proto" => hop.origin.is_https = is_https(&value),
                    b"host" => hop.host = Some(value),
                    _ => {}
                }
                rest = trim(rest);
            }
            let Some((separator, next)) = rest.split_first() else {
                break;
            };
            rest = trim(next);
            match separator {
                b',' => break,
                b';' => {}
                _ => return None,
            }
        }
        if !names.is_empty() {
            hops.push(hop);
        }
    }
    Some(hops)
}

/// Splits a value from the text after it. Some proxies leave out the quotes that an address with a `:` needs.
fn take_value(text: &[u8]) -> Option<(Vec<u8>, &[u8])> {
    let Some(mut rest) = text.strip_prefix(b"\"") else {
        let is_part = |byte: u8| is_name(&[byte]) || matches!(byte, b':' | b'[' | b']');
        let end = text.iter().position(|byte| !is_part(*byte));
        let (value, rest) = text.split_at(end.unwrap_or(text.len()));
        return (!value.is_empty()).then(|| (value.to_vec(), rest));
    };
    let mut value = Vec::new();
    loop {
        let (byte, next) = match rest {
            [b'"', rest @ ..] => return Some((value, rest)),
            [b'\\', byte, rest @ ..] | [byte, rest @ ..] => (*byte, rest),
            [] => return None,
        };
        value.push(byte);
        rest = next;
    }
}
