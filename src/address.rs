use std::{error::Error, fmt, net::IpAddr, str::FromStr};

/// A range of IP addresses, such as `10.0.0.0/8` or `2001:db8::/32`. An address without a `/` is a range
/// of one.
///
/// ```
/// use hokuchi::AddressRange;
///
/// let range: AddressRange = "192.0.2.0/24".parse()?;
/// assert!(range.contains("192.0.2.7".parse()?));
/// // The same address in the form that an IPv6 socket reports.
/// assert!(range.contains("::ffff:192.0.2.7".parse()?));
/// assert!(!range.contains("192.0.3.7".parse()?));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// An IPv4 address inside IPv6, such as `::ffff:192.0.2.7`, counts as the IPv4 address, both in a range and
/// in [`contains`](Self::contains). So `::/0` has every IPv6 address, but no IPv4 address.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct AddressRange {
    first: IpAddr,
    /// How many bits at the start are the same in all addresses of the range.
    prefix: u8,
}

impl AddressRange {
    /// Returns whether the address is in the range.
    pub fn contains(&self, address: IpAddr) -> bool {
        let address = address.to_canonical();
        address.is_ipv4() == self.first.is_ipv4()
            && bits(address) & first_bits(self.prefix) == bits(self.first)
    }
}

/// Reads a range such as `10.0.0.0/8`. The address must be the first one of the range, so `10.0.0.1/8` is
/// invalid.
impl FromStr for AddressRange {
    type Err = InvalidRange;

    fn from_str(text: &str) -> Result<Self, InvalidRange> {
        let (address, prefix) = match text.split_once('/') {
            Some((address, prefix)) => (address, Some(prefix)),
            None => (text, None),
        };
        let address: IpAddr = address.parse().map_err(|_| InvalidRange)?;
        let prefix = match prefix {
            Some(prefix) => parse_prefix(prefix).ok_or(InvalidRange)?,
            None => width(address),
        };
        let first = address.to_canonical();
        // An IPv4 address inside IPv6 has 96 bits in front of it.
        let prefix = prefix.checked_sub(width(address) - width(first));
        let prefix = prefix.filter(|prefix| *prefix <= width(first));
        let range = Self {
            first,
            prefix: prefix.ok_or(InvalidRange)?,
        };
        if !range.contains(first) {
            return Err(InvalidRange);
        }
        Ok(range)
    }
}

impl fmt::Display for AddressRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.first, self.prefix)
    }
}

/// The error for a text that is not an [`AddressRange`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidRange;

impl fmt::Display for InvalidRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid range of IP addresses")
    }
}

impl Error for InvalidRange {}

fn parse_prefix(text: &str) -> Option<u8> {
    let is_number = text.bytes().all(|byte| byte.is_ascii_digit());
    let has_zero = text.len() > 1 && text.starts_with('0');
    text.parse().ok().filter(|_| is_number && !has_zero)
}

fn width(address: IpAddr) -> u8 {
    if address.is_ipv4() { 32 } else { 128 }
}

/// Returns the bits of an address, followed by zeros for IPv4.
fn bits(address: IpAddr) -> u128 {
    match address {
        IpAddr::V4(address) => u128::from(address.to_bits()) << 96,
        IpAddr::V6(address) => address.to_bits(),
    }
}

/// Returns a number whose first `count` bits are 1.
fn first_bits(count: u8) -> u128 {
    u128::MAX.checked_shl(128 - u32::from(count)).unwrap_or(0)
}
