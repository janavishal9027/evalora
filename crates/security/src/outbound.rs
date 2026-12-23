//! Guards against server-side request forgery through user-supplied URLs.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use url::{Host, Url};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UrlError {
    #[error("Enter a full URL such as https://api.example.com/v1.")]
    Invalid,
    #[error("Use an https:// address.")]
    NotHttps,
    #[error("This server does not allow private or local addresses.")]
    Private,
}

/// Checks a URL's form and any literal IP address in it. Hostnames are checked
/// again when they resolve, because DNS can change between check and use.
pub fn check_url(value: &str, allow_private: bool) -> Result<Url, UrlError> {
    let url = Url::parse(value.trim()).map_err(|_| UrlError::Invalid)?;
    if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() || url.password().is_some() {
        return Err(UrlError::Invalid);
    }
    if allow_private {
        return Ok(url);
    }
    if url.scheme() != "https" {
        return Err(UrlError::NotHttps);
    }
    let public = match url.host() {
        Some(Host::Ipv4(ip)) => is_public_ip(ip.into()),
        Some(Host::Ipv6(ip)) => is_public_ip(ip.into()),
        Some(Host::Domain(name)) => name != "localhost" && !name.ends_with(".localhost"),
        None => return Err(UrlError::Invalid),
    };
    if public { Ok(url) } else { Err(UrlError::Private) }
}

pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => is_public_v6(ip),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local() // includes the 169.254.169.254 metadata service
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.is_documentation()
        || a == 0
        || a >= 240
        || (a == 100 && (64..128).contains(&b)) // carrier-grade NAT
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (18..20).contains(&b)))
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_v4(v4);
    }
    let first = ip.segments()[0];
    // Only 2000::/3 is global unicast. 2002::/16 (6to4) and 2001::/32 (Teredo) can embed private IPv4.
    (first & 0xe000) == 0x2000 && first != 0x2002 && !(first == 0x2001 && ip.segments()[1] == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_internal_addresses() {
        for url in [
            "https://127.0.0.1/v1",
            "https://10.0.0.8",
            "https://169.254.169.254/latest/meta-data",
            "https://[::1]/",
            "https://[::ffff:10.0.0.1]/",
            "https://[fd00::1]/",
            "https://localhost:11434",
            "https://0x7f000001/",
        ] {
            assert_eq!(check_url(url, false), Err(UrlError::Private), "{url}");
        }
    }

    #[test]
    fn requires_https_unless_private_hosts_are_allowed() {
        assert_eq!(check_url("http://api.example.com", false), Err(UrlError::NotHttps));
        assert!(check_url("https://api.example.com/v1", false).is_ok());
        assert!(check_url("http://localhost:11434/v1", true).is_ok());
    }

    #[test]
    fn rejects_other_schemes_and_embedded_credentials() {
        for url in ["file:///etc/passwd", "ftp://example.com", "https://user:pw@example.com", "nonsense"] {
            assert_eq!(check_url(url, true), Err(UrlError::Invalid), "{url}");
        }
    }
}
