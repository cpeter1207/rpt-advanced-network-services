//! Outbound ASL number lookup for one selected account. Station admission,
//! account currency, identity checks and inbound source proofs stay with Product.
//! Adapted from rust/product/src/directory.rs and rust/peer-support/src/allstarlink.rs.

mod account;
mod destination;
mod resolver;
pub use account::{AccountDirectory, RegisteredTarget};
pub use destination::Destination;
pub use resolver::Resolver;

use std::{
    collections::BTreeMap,
    net::{IpAddr, SocketAddr},
    num::NonZeroU16,
};

/// The existing ASL directory lookup method. Static rows precede all three.
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum LookupMethod {
    /// Try DNS first, then the external directory on a miss or outage.
    Both,
    /// Consult only DNS after the static selection.
    Dns,
    /// Consult only the external directory after the static selection.
    File,
}

impl TryFrom<u32> for LookupMethod {
    type Error = DirectoryError;

    fn try_from(method: u32) -> Result<Self, Self::Error> {
        match method {
            0 => Ok(Self::Both),
            1 => Ok(Self::Dns),
            2 => Ok(Self::File),
            _ => Err(DirectoryError::InvalidRecord),
        }
    }
}

/// A selected managed row. Neither account credentials nor an inbound source
/// address participate in outbound resolution.
#[derive(Clone, Copy)]
pub struct StaticNode<'a> {
    /// Exact static key, preserved as digits including any leading zeroes.
    pub node: &'a str,
    /// The host component alone, not a URI, user or port.
    pub host: &'a str,
    /// UDP port selected in the existing account configuration.
    pub port: NonZeroU16,
}

/// Inert input from the selected generation. An uploaded directory replaces
/// the file-backed record even when it has no matching row. Never open a path
/// provided by a peer. A captured read failure matters only if the feed wins.
#[derive(Clone, Copy)]
enum External<'a> {
    /// Borrow the immutable account upload for the duration of this operation.
    Contents(&'a str),
    /// A preselected file-backed result; no configured file is an empty result.
    Record(Result<Option<&'a str>, BackendError>),
}

/// Immutable lookup inputs, borrowed only while the account owner remains
/// pinned. Share the existing bounded upload; never clone a feed per dial.
#[derive(Clone, Copy)]
struct RouteSnapshot<'a> {
    /// Configured resolution order for this account.
    pub method: LookupMethod,
    /// Only the matching static row, if any.
    pub registered: Option<StaticNode<'a>>,
    /// The effective external data, never a host pathname.
    pub external: External<'a>,
}

/// Distinguish unavailable DNS from an authoritative rejection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackendError {
    /// An authoritative answer or backend contract is invalid.
    Rejected,
    /// DNS is unavailable; the selected method determines whether to fall back.
    Unavailable,
}

/// Outbound diagnostics retain the controller diagnostic numbers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum DirectoryError {
    /// Invalid identity or authoritative record.
    InvalidRecord = 1,
    /// No selected directory supplied a destination.
    NotFound = 3,
    /// The DNS-only backend was unavailable.
    DnsFailed = 4,
}

/// DNS operations supplied by the gateway's bounded resolver worker.
pub trait Backend {
    /// Select a service target, or no record to use the ordinary node domain.
    fn srv(&self, service: &str) -> Result<Option<(String, u16)>, BackendError>;
    /// Return ordered numeric answers for this host and port.
    fn addresses(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, BackendError>;
}

impl RouteSnapshot<'_> {
    /// Resolve one ASL destination. A selected row or DNS answer is authoritative:
    /// invalid or unusable answers never authorize another source or a redial.
    fn outbound_endpoint(
        &self,
        backend: &impl Backend,
        destination: &Destination,
    ) -> Result<SocketAddr, DirectoryError> {
        if let Some(address) = self.primary(backend, destination)? {
            return Ok(address);
        }
        let node = destination.as_str();
        let record = match self.external {
            External::Contents(text) => directory_record(text, node),
            External::Record(result) => result.map_err(|_| DirectoryError::InvalidRecord)?,
        };
        external_endpoint(backend, node, record.ok_or(DirectoryError::NotFound)?)
    }

    // A miss is the only result that permits consulting the external feed.
    fn primary(
        &self,
        backend: &impl Backend,
        destination: &Destination,
    ) -> Result<Option<SocketAddr>, DirectoryError> {
        let node = destination.as_str();
        if let Some(row) = self.registered {
            if row.node != node {
                return Err(DirectoryError::InvalidRecord);
            }
            let host = match row.host.parse::<std::net::Ipv6Addr>() {
                Ok(ip) => url::Host::Ipv6(ip),
                Err(_) => url::Host::parse(row.host).map_err(|_| DirectoryError::InvalidRecord)?,
            };
            return resolve_host(backend, host, row.port.get()).map(Some);
        }
        if self.method != LookupMethod::File {
            match dns(backend, node) {
                Ok(Some(endpoint)) => return Ok(Some(endpoint)),
                Ok(None) => {}
                Err(DirectoryError::DnsFailed) if self.method == LookupMethod::Both => {}
                Err(error) => return Err(error),
            }
        }
        if self.method == LookupMethod::Dns {
            return Err(DirectoryError::NotFound);
        }
        Ok(None)
    }
}

fn dns(backend: &impl Backend, node: &str) -> Result<Option<SocketAddr>, DirectoryError> {
    let (host, port) = backend
        .srv(&format!("_iax._udp.{node}.nodes.allstarlink.org"))
        .map_err(dns_error)?
        .unwrap_or_else(|| (format!("{node}.nodes.allstarlink.org"), 4569));
    let Some(address) = backend
        .addresses(&host, port)
        .map_err(dns_error)?
        .into_iter()
        .next()
    else {
        return Ok(None);
    };
    let endpoint = SocketAddr::new(address, port);
    if endpoint.port() == 0 {
        return Err(DirectoryError::InvalidRecord);
    }
    Ok(Some(endpoint))
}

fn external_endpoint(
    backend: &impl Backend,
    node: &str,
    record: &str,
) -> Result<SocketAddr, DirectoryError> {
    let (target, address) = record
        .split_once(',')
        .ok_or(DirectoryError::InvalidRecord)?;
    let authority = target
        .strip_prefix("radio@")
        .and_then(|target| target.strip_suffix(&format!("/{node}")))
        .ok_or(DirectoryError::InvalidRecord)?;
    address
        .parse::<IpAddr>()
        .map_err(|_| DirectoryError::InvalidRecord)?;
    if authority.is_empty() || record.bytes().any(|b| b.is_ascii_whitespace() || b == 0) {
        return Err(DirectoryError::InvalidRecord);
    }
    if authority.contains(['/', '@', '\\', '?', '#']) {
        return Err(DirectoryError::InvalidRecord);
    }
    if let Ok(address) = authority.parse::<SocketAddr>() {
        return (address.port() != 0)
            .then_some(address)
            .ok_or(DirectoryError::InvalidRecord);
    }
    let literal = authority
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(authority);
    let (host, port) = match literal.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => (url::Host::Ipv4(ip), 4569),
        Ok(IpAddr::V6(ip)) => (url::Host::Ipv6(ip), 4569),
        Err(_) => {
            let (name, port) = match authority.split_once(':') {
                Some((name, port)) => (
                    name,
                    port.parse::<NonZeroU16>()
                        .map_err(|_| DirectoryError::InvalidRecord)?
                        .get(),
                ),
                None => (authority, 4569),
            };
            (
                url::Host::parse(name).map_err(|_| DirectoryError::InvalidRecord)?,
                port,
            )
        }
    };
    resolve_host(backend, host, port)
}

fn resolve_host(
    backend: &impl Backend,
    host: url::Host<String>,
    port: u16,
) -> Result<SocketAddr, DirectoryError> {
    let ip = match host {
        url::Host::Domain(name) => backend
            .addresses(&name, port)
            .map_err(dns_error)?
            .into_iter()
            .next()
            .ok_or(DirectoryError::NotFound)?,
        url::Host::Ipv4(ip) => IpAddr::V4(ip),
        url::Host::Ipv6(ip) => IpAddr::V6(ip),
    };
    Ok(SocketAddr::new(ip, port))
}

fn dns_error(error: BackendError) -> DirectoryError {
    match error {
        BackendError::Rejected => DirectoryError::InvalidRecord,
        BackendError::Unavailable => DirectoryError::DnsFailed,
    }
}

/// Extract the first record for the exact remote node in an Asterisk `[extnodes]` section.
fn directory_record<'a>(contents: &'a str, remote: &str) -> Option<&'a str> {
    let mut extnodes = false;
    let contents = contents.strip_prefix('\u{feff}').unwrap_or(contents);
    for line in contents.lines() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            extnodes = &line[1..line.len() - 1] == "extnodes";
            continue;
        }
        if !extnodes || line.is_empty() || line.starts_with([';', '#']) {
            continue;
        }
        let Some((node, value)) = line.split_once('=') else {
            continue;
        };
        if node.trim() == remote {
            return Some(value.trim());
        }
    }
    None
}

#[cfg(test)]
mod tests;
