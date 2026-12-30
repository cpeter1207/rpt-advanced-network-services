//! The immutable account view belongs to the gateway, never to a call command.
use super::*;
use serde::Deserialize;

/// A configured static entry. The node number is the key in the account map.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegisteredTarget {
    /// Configured hostname or numeric literal without credentials.
    pub host: String,
    /// Configured IAX port.
    pub port: NonZeroU16,
}

/// Directory data held for a single active account generation. A replacement
/// gets its own view. No credentials, paths or inbound permissions are copied.
pub struct AccountDirectory<'a, B> {
    /// The resolver available to the account's non-media worker.
    pub backend: &'a B,
    /// How to handle a miss after checking registered nodes.
    pub method: LookupMethod,
    /// Nodes keyed by the exact digit sequence, including leading zeroes.
    pub registered: &'a BTreeMap<String, RegisteredTarget>,
    /// Present uploads replace the file even when empty.
    pub upload: Option<&'a str>,
    /// Host-supplied contents of the authorized account file, never a wire path.
    pub file: Result<Option<&'a str>, BackendError>,
}

impl<B: Backend> AccountDirectory<'_, B> {
    /// Accept only the dialed number. The gateway chooses the directory source,
    /// host and port; no caller-supplied address can override the selection.
    pub fn lookup(&self, destination: &Destination) -> Result<SocketAddr, DirectoryError> {
        self.snapshot(destination)
            .outbound_endpoint(self.backend, destination)
    }

    /// Check static and DNS authority once. Only a successful miss permits the
    /// dial worker to ask the station for the authorized file.
    pub fn before_file(
        &self,
        destination: &Destination,
    ) -> Result<Option<SocketAddr>, DirectoryError> {
        self.snapshot(destination)
            .primary(self.backend, destination)
    }

    fn snapshot<'a>(&'a self, destination: &'a Destination) -> RouteSnapshot<'a> {
        let external = match (self.upload, self.file) {
            (Some(text), _) | (None, Ok(Some(text))) => External::Contents(text),
            (None, Ok(None)) => External::Record(Ok(None)),
            (None, Err(error)) => External::Record(Err(error)),
        };
        RouteSnapshot {
            method: self.method,
            registered: self
                .registered
                .get(destination.as_str())
                .map(|row| StaticNode {
                    node: destination.as_str(),
                    host: &row.host,
                    port: row.port,
                }),
            external,
        }
    }
}
