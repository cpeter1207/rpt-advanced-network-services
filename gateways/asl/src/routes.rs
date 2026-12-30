//! Immutable routing data for one authenticated, single-use number grant.
//! Only the worker selects an exact row, interprets a feed or performs DNS.
use crate::{Control, EXCHANGE, reply};
use rpt_advanced_asl_gateway::directory::{
    AccountDirectory, Destination, DirectoryError, LookupMethod, RegisteredTarget, Resolver,
};
use rptadv_gateway_pcm::now_ns;
use rptadv_json::{BorrowedChildren, decode_borrowed};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::time::timeout;
use zeroize::Zeroizing;

// Account configuration permits a 512 KiB upload plus the managed rows.
// The control channel remains capped at 8 KiB per frame.
const LIMIT: usize = 8 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    method: u32,
    registered: BTreeMap<String, RegisteredTarget>,
    contents: Option<String>,
    file_available: bool,
}

pub(super) struct Routes {
    method: LookupMethod,
    registered: BTreeMap<String, RegisteredTarget>,
    contents: Option<String>,
    file_available: bool,
    providers: PathBuf,
}

impl Routes {
    // The station offers only already-authorized files. No station path is
    // meaningful in this service. An empty upload still masks the file.
    fn decode(bytes: &[u8], directory: &Path) -> Option<Self> {
        let BorrowedChildren::Object(fields) = decode_borrowed(bytes).ok()?.children else {
            return None;
        };
        let BorrowedChildren::Object(rows) = &fields.get("registered")?.children else {
            return None;
        };
        if rows
            .values()
            .any(|row| !matches!(row.children, BorrowedChildren::Object(_)))
        {
            return None;
        }
        let view: Snapshot = serde_json::from_slice(bytes).ok()?;
        let method = LookupMethod::try_from(view.method).ok()?;
        for node in view.registered.keys() {
            Destination::parse(node.clone())?;
        }
        if view.contents.is_some() && view.file_available {
            return None;
        }
        Some(Self {
            method,
            registered: view.registered,
            contents: view.contents,
            file_available: view.file_available,
            providers: directory.into(),
        })
    }

    // The authenticated exchange timeout bounds the complete snapshot. Never
    // spin on a short chunk or consume the next grant as part of this one.
    pub(super) async fn receive(
        control: &mut Control,
        length: usize,
        directory: &Path,
    ) -> Option<Arc<Self>> {
        let bytes = receive_blocks(control, length).await?;
        Self::decode(&bytes, directory).map(Arc::new)
    }

    fn lookup(
        &self,
        number: &Destination,
        file: Option<&str>,
    ) -> Result<Option<SocketAddr>, DirectoryError> {
        // SAFETY: the installed unit supplies this path, never the station.
        let resolver = unsafe { Resolver::load(&self.providers) }
            .map_err(|_| DirectoryError::InvalidRecord)?;
        let account = AccountDirectory {
            backend: &resolver,
            method: self.method,
            registered: &self.registered,
            upload: self.contents.as_deref(),
            file: Ok(file),
        };
        if self.file_available && file.is_none() {
            return account.before_file(number);
        }
        // A file reply resumes only the pending external step. In particular
        // it must not send a second DNS query after an earlier miss.
        let method = if file.is_some() {
            LookupMethod::File
        } else {
            self.method
        };
        AccountDirectory { method, ..account }
            .lookup(number)
            .map(Some)
    }
}

async fn receive_blocks(control: &mut Control, length: usize) -> Option<Zeroizing<Vec<u8>>> {
    if !(1..=LIMIT).contains(&length) {
        return None;
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(length));
    while bytes.len() < length {
        let block = control.receive_bytes().await.ok()?;
        if block.len() != (length - bytes.len()).min(8192) {
            return None;
        }
        bytes.extend_from_slice(&block);
    }
    Some(bytes)
}

/// Never hold the call setup loop in libc. A dropped lookup task cannot dial.
/// Verify an RF command target without activating a listener or creating a call.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TargetCheck {
    endpoint: uuid::Uuid,
    destination: String,
    expires: u64,
}

impl TargetCheck {
    pub(super) async fn check(
        self,
        control: &mut Control,
        selection: &crate::Selection,
    ) -> Option<Value> {
        let now = now_ns();
        if self.endpoint.is_nil() || self.expires <= now || self.expires > now + 600_000_000_000 {
            return None;
        }
        let number = Destination::parse(self.destination)?;
        let routes = selection.routes.as_ref()?.clone();
        let mut receipt = json!({"grant":selection.grant,"endpoint":self.endpoint,"sequence":1});
        let resolved = resolve(control, routes, &number, receipt.clone(), self.expires).await?;
        receipt["state"] = json!(if resolved.is_some() {
            "verified"
        } else {
            "refused"
        });
        Some(receipt)
    }
}

/// Revalidate the caller's selection after lookup and before starting IAX.
pub(super) async fn resolve(
    control: &mut Control,
    routes: Arc<Routes>,
    number: &Destination,
    receipt: Value,
    expires: u64,
) -> Option<Option<SocketAddr>> {
    let remaining = expires.checked_sub(now_ns())?;
    let lookup = async {
        let view = routes.clone();
        let node = number.clone();
        let first = tokio::select! {
            biased;
            () = control.interrupted() => return None,
            answer = tokio::task::spawn_blocking(move || view.lookup(&node, None)) => answer.ok()?,
        };
        let address = match first {
            Ok(Some(address)) => address,
            Err(_) => return Some(None),
            Ok(None) => {
                let bytes = read_directory(control, &receipt).await?;
                let node = number.clone();
                let resumed = tokio::task::spawn_blocking(move || {
                    let text = std::str::from_utf8(&bytes).ok()?;
                    routes.lookup(&node, Some(text)).ok().flatten()
                });
                let answer = tokio::select! {
                    biased;
                    () = control.interrupted() => return None,
                    answer = resumed => answer.ok()?,
                };
                let Some(address) = answer else {
                    return Some(None);
                };
                address
            }
        };
        confirm(control, address, receipt, expires, now_ns()).await
    };
    timeout(std::time::Duration::from_nanos(remaining), lookup)
        .await
        .ok()?
}

// Single-use request. Neither side may select another account or send a path.
async fn read_directory(control: &mut Control, receipt: &Value) -> Option<Zeroizing<Vec<u8>>> {
    let mut request = receipt.clone();
    request["state"] = json!("directory");
    reply(control, request).await?;
    let response = control.receive().await.ok()?;
    let length = usize::try_from(response["op"]["directory"]["bytes"].as_u64()?).ok()?;
    let expected = json!({"grant":receipt["grant"],"op":{"directory":{
        "endpoint":receipt["endpoint"],"sequence":receipt["sequence"],"bytes":length
    }}});
    if response != expected {
        return None;
    }
    if length == 0 {
        return Some(Zeroizing::new(Vec::new()));
    }
    receive_blocks(control, length).await
}

async fn confirm(
    control: &mut Control,
    address: SocketAddr,
    mut receipt: Value,
    expires: u64,
    completed: u64,
) -> Option<Option<SocketAddr>> {
    if completed >= expires {
        return Some(None);
    }
    receipt["state"] = json!("resolved");
    reply(control, receipt.clone()).await?;
    let expected = json!({"grant":receipt["grant"], "op":{"confirm_route":{
        "endpoint":receipt["endpoint"],"sequence":receipt["sequence"]
    }}});
    let confirmation = timeout(EXCHANGE, control.receive()).await.ok()?.ok()?;
    (confirmation == expected && now_ns() < expires).then_some(Some(address))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::UnixStream;

    async fn pair() -> (Control, Control) {
        let (station, worker) = UnixStream::pair().unwrap();
        let uid = rptadv_station_ipc::service_uid();
        let (station, worker) = tokio::join!(
            Control::connect(station, uid, None),
            Control::negotiate(worker, uid)
        );
        (station.unwrap(), worker.unwrap())
    }

    #[tokio::test]
    async fn directory_reply_is_single_grant_bounded_and_may_be_empty() {
        let receipt = json!({"grant":{"generation":4},"endpoint":"leg","sequence":1});
        for mode in ["empty", "stale", "oversize", "short", "size", "path"] {
            let (mut station, mut worker) = pair().await;
            let caller = async {
                assert_eq!(
                    station.receive().await.unwrap(),
                    json!({"grant":{"generation":4},"state":"directory","endpoint":"leg","sequence":1})
                );
                let mut body = json!({"grant":{"generation":4},"op":{"directory":{
                    "endpoint":"leg","sequence":1,"bytes":0
                }}});
                let query = &mut body["op"]["directory"];
                match mode {
                    "stale" => query["endpoint"] = json!("other"),
                    "oversize" => query["bytes"] = json!(LIMIT + 1),
                    "short" => query["bytes"] = json!(3),
                    "size" => query["bytes"] = json!(-1),
                    "path" => query["path"] = json!("unexpected"),
                    _ => {}
                }
                station.send(&body).await.unwrap();
                if mode == "short" {
                    station.send_bytes(b"ab").await.unwrap();
                }
            };
            let (_, data) = tokio::join!(caller, read_directory(&mut worker, &receipt));
            if mode == "empty" {
                assert!(data.unwrap().is_empty());
            } else {
                assert!(data.is_none());
            }
        }
    }

    #[tokio::test]
    async fn invalid_frames_never_become_an_empty_feed() {
        let path = Path::new("/dev/null");
        let (mut station, mut worker) = pair().await;
        for length in [0, LIMIT + 1] {
            assert!(Routes::receive(&mut worker, length, path).await.is_none());
        }
        station.send_bytes(b"{}").await.unwrap();
        assert!(Routes::receive(&mut worker, 3, path).await.is_none());
        assert!(Routes::decode(b"[]", path).is_none());
        let data = br#"{"method":2,"registered":{},"file_available":true}"#;
        let routes = Routes::decode(data, path).unwrap();
        assert!(routes.file_available);
    }

    #[tokio::test]
    async fn pending_feed_still_serves_only_the_exact_registered_number() {
        let data = br#"{"method":2,"registered":{"007":{"host":"127.0.0.1","port":4569}},"file_available":true}"#;
        let path = std::env::var_os("RPT_ADVANCED_LIBDIR").unwrap();
        let routes = Arc::new(Routes::decode(data, Path::new(&path)).unwrap());
        let exact = Destination::parse("007".into()).unwrap();
        let other = Destination::parse("7".into()).unwrap();
        let expected = "127.0.0.1:4569".parse().unwrap();
        assert_eq!(routes.lookup(&exact, None), Ok(Some(expected)));
        assert_eq!(routes.lookup(&other, None), Ok(None));

        // A withdrawn caller cannot receive a positive resolution receipt.
        let (station, mut worker) = pair().await;
        drop(station);
        let expires = now_ns() + 2_000_000_000;
        let answer = resolve(&mut worker, routes, &exact, json!({}), expires).await;
        assert_eq!(answer, None);
        assert!(now_ns() < expires);
    }

    #[test]
    fn lookup_deadline_cancels_a_queued_result_before_confirmation() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .max_blocking_threads(1)
            .build()
            .unwrap();
        runtime.block_on(async {
            let (mut station, mut worker) = pair().await;
            let data = br#"{"method":2,"registered":{"7":{"host":"127.0.0.1","port":4569}},"file_available":false}"#;
            let path = std::env::var_os("RPT_ADVANCED_LIBDIR").unwrap();
            let routes = Arc::new(Routes::decode(data, Path::new(&path)).unwrap());
            let number = Destination::parse("7".into()).unwrap();
            let address = "127.0.0.1:4569".parse().unwrap();
            assert_eq!(
                confirm(&mut worker, address, json!({}), 42, 42).await,
                Some(None)
            );

            // Occupy the only blocking thread until the deadline has fired.
            let (release, wait) = std::sync::mpsc::channel();
            let (entered, ready) = tokio::sync::oneshot::channel();
            let blocker = tokio::task::spawn_blocking(move || {
                entered.send(()).unwrap();
                let _ = wait.recv();
            });
            ready.await.unwrap();
            let expires = now_ns() + 50_000_000;
            let answer = resolve(&mut worker, routes, &number, json!({}), expires).await;
            release.send(()).unwrap();
            blocker.await.unwrap();
            assert_eq!(answer, None);
            assert!(now_ns() >= expires);
            drop(worker);
            assert!(station.receive().await.is_err());
        });
    }
}
