//! Synchronous adapter for a control worker. Never call it on the audio thread.
use super::{Backend, BackendError};
use crate::abi::rptadv_resolver_descriptor_v1 as Descriptor;
use libloading::Library;
use std::{
    ffi::c_void,
    net::{IpAddr, SocketAddr},
    path::Path,
    ptr::{self, NonNull},
};

/// One account worker's system resolver. It owns its provider until teardown.
pub struct Resolver {
    table: NonNull<Descriptor>,
    context: NonNull<c_void>,
    _library: Library,
}

impl Resolver {
    /// Load the installed DNS provider from the worker's trusted SDK directory.
    ///
    /// # Safety
    /// The administrator-selected directory must contain trusted native code
    /// implementing the synchronous resolver v1 calling and ownership contract.
    pub unsafe fn load(directory: &Path) -> Result<Self, BackendError> {
        // SAFETY: only the configured installation directory is used.
        let library = unsafe { Library::new(directory.join("librptadv_resolver_adapter.so.1")) }
            .map_err(|_| BackendError::Unavailable)?;
        // SAFETY: v1 returns a borrowed immutable descriptor until library unload.
        let table = unsafe {
            let get = library
                .get::<unsafe extern "C" fn() -> *const Descriptor>(
                    b"rptadv_resolver_adapter_descriptor_v1\0",
                )
                .map_err(|_| BackendError::Rejected)?;
            NonNull::new(get().cast_mut()).ok_or(BackendError::Rejected)?
        };
        // SAFETY: the library owns the descriptor until this worker drops it.
        let context = unsafe { Self::open_context(table) }?;
        Ok(Self {
            table,
            context,
            _library: library,
        })
    }

    // SAFETY: the provider must expose its size word and honor its advertised
    // extent. The caller retains the table until the context is destroyed.
    unsafe fn open_context(table: NonNull<Descriptor>) -> Result<NonNull<c_void>, BackendError> {
        // SAFETY: inspect the fixed size word before borrowing the full table.
        let size = unsafe { table.as_ptr().cast::<u32>().read() };
        if (size as usize) < size_of::<Descriptor>() {
            return Err(BackendError::Rejected);
        }
        // SAFETY: the complete table is present and the library remains loaded.
        let api = unsafe { table.as_ref() };
        if api.abi_version != 1
            || api.capability != *b"rptadv.resolver\0"
            || api.resolve_srv.is_none()
            || api.resolve_addresses.is_none()
        {
            return Err(BackendError::Rejected);
        }
        let create = api.create.ok_or(BackendError::Rejected)?;
        let destroy = api.destroy.ok_or(BackendError::Rejected)?;
        let mut context = ptr::null_mut();
        // SAFETY: writable output, with a matching destructor on every owned path.
        if unsafe { create(&mut context) } != 0 {
            if !context.is_null() {
                unsafe { destroy(context) };
            }
            return Err(BackendError::Unavailable);
        }
        NonNull::new(context).ok_or(BackendError::Rejected)
    }

    fn api(&self) -> &Descriptor {
        // SAFETY: load checked the table and self retains the library.
        unsafe { self.table.as_ref() }
    }
}

impl Drop for Resolver {
    fn drop(&mut self) {
        // SAFETY: this worker owns the only context and all lookups are synchronous.
        unsafe { self.api().destroy.unwrap()(self.context.as_ptr()) };
    }
}

type Answers<T> = Result<T, BackendError>;

fn finish<T>(status: i32, answers: Answers<T>) -> Answers<T> {
    let answers = answers?;
    match status {
        0 => Ok(answers),
        1.. => Err(BackendError::Unavailable),
        _ => Err(BackendError::Rejected),
    }
}

// SAFETY: only used inside a synchronous provider callback. Copy before returning.
unsafe fn copy_text(data: *const u8, len: usize) -> Answers<String> {
    if data.is_null() || len == 0 || len > 255 {
        return Err(BackendError::Rejected);
    }
    let bytes = unsafe { std::slice::from_raw_parts(data, len) };
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|_| BackendError::Rejected)
}

type Service = Option<(String, u16)>;

unsafe extern "C" fn target(output: *mut c_void, data: *const u8, len: usize, port: u16) {
    // SAFETY: srv supplies this unique result slot for the duration of the query.
    let slot = unsafe { &mut *output.cast::<Answers<Service>>() };
    *slot = if matches!(slot, Ok(None)) && port != 0 {
        unsafe { copy_text(data, len) }.map(|host| Some((host, port)))
    } else {
        Err(BackendError::Rejected)
    };
}

unsafe extern "C" fn address(output: *mut c_void, data: *const u8, len: usize) {
    // SAFETY: addresses supplies this unique result slot for the synchronous query.
    let slot = unsafe { &mut *output.cast::<Answers<Vec<IpAddr>>>() };
    let endpoint = unsafe { copy_text(data, len) }
        .ok()
        .and_then(|s| s.parse::<SocketAddr>().ok());
    match (slot.as_mut(), endpoint) {
        (Ok(rows), Some(addr)) => rows.push(addr.ip()),
        _ => *slot = Err(BackendError::Rejected),
    }
}

impl Backend for Resolver {
    fn srv(&self, service: &str) -> Answers<Service> {
        let mut response: Answers<Service> = Ok(None);
        // SAFETY: the provider consumes both borrows before returning.
        let status = unsafe {
            self.api().resolve_srv.unwrap()(
                self.context.as_ptr(),
                service.as_ptr(),
                service.len(),
                Some(target),
                ptr::from_mut(&mut response).cast(),
            )
        };
        finish(status, response)
    }

    fn addresses(&self, host: &str, port: u16) -> Answers<Vec<IpAddr>> {
        let endpoint = format!("{host}:{port}");
        let mut response: Answers<Vec<IpAddr>> = Ok(Vec::new());
        // SAFETY: the provider consumes both borrows before returning.
        let status = unsafe {
            self.api().resolve_addresses.unwrap()(
                self.context.as_ptr(),
                endpoint.as_ptr(),
                endpoint.len(),
                Some(address),
                ptr::from_mut(&mut response).cast(),
            )
        };
        finish(status, response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use BackendError::{Rejected, Unavailable};

    #[test]
    fn incompatible_tables_and_failed_initialization_never_start_a_lookup() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static RELEASES: AtomicUsize = AtomicUsize::new(0);

        unsafe extern "C" fn fail(_: *mut *mut c_void) -> i32 {
            1
        }

        unsafe extern "C" fn partial(out: *mut *mut c_void) -> i32 {
            // SAFETY: the caller supplies one writable context slot.
            unsafe { out.write(Box::into_raw(Box::new(42_u8)).cast()) };
            1
        }

        unsafe extern "C" fn release(context: *mut c_void) {
            // SAFETY: only partial transfers ownership of a boxed byte.
            unsafe { drop(Box::from_raw(context.cast::<u8>())) };
            RELEASES.fetch_add(1, Ordering::SeqCst);
        }

        let directory = std::env::var_os("RPT_ADVANCED_LIBDIR").unwrap();
        // SAFETY: retain the installed library while borrowing its function pointers.
        let backend = unsafe { Resolver::load(Path::new(&directory)) }.unwrap();
        let check = |mut table: Descriptor| {
            // SAFETY: a full local copy lives through initialization. Every
            // accepted create callback below returns failure with its own cleanup.
            unsafe { Resolver::open_context(NonNull::from(&mut table)) }
        };
        let api = *backend.api();
        let mut short = api;
        short.struct_size = 4;
        assert_eq!(check(short), Err(Rejected));
        let mut version = api;
        version.abi_version = 2;
        assert_eq!(check(version), Err(Rejected));
        let mut other = api;
        other.capability = [0; 16];
        assert_eq!(check(other), Err(Rejected));
        let mut no_srv = api;
        no_srv.resolve_srv = None;
        assert_eq!(check(no_srv), Err(Rejected));
        let mut missing = api;
        missing.resolve_addresses = None;
        assert_eq!(check(missing), Err(Rejected));
        let mut provider = api;
        provider.create = Some(fail);
        provider.destroy = Some(release);
        assert_eq!(check(provider), Err(Unavailable));
        assert_eq!(RELEASES.load(Ordering::SeqCst), 0);
        provider.create = Some(partial);
        assert_eq!(check(provider), Err(Unavailable));
        assert_eq!(RELEASES.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn installed_provider_accepts_a_numeric_endpoint_without_network() {
        let directory = std::env::var_os("RPT_ADVANCED_LIBDIR").unwrap();
        // SAFETY: the isolated worker test uses the signed native SDK directory.
        let backend = unsafe { Resolver::load(Path::new(&directory)) }.unwrap();
        assert_eq!(
            backend.addresses("127.0.0.1", 4569),
            Ok(vec![IpAddr::from([127, 0, 0, 1])])
        );
        assert_eq!(backend.srv("invalid\0host"), Err(Unavailable));
        assert!(matches!(
            unsafe { Resolver::load(Path::new("/dev/null")) },
            Err(Unavailable)
        ));
    }

    #[test]
    fn distinct_failure_status_and_empty_srv_are_preserved() {
        assert_eq!(finish(0, Ok(None::<u16>)), Ok(None));
        assert_eq!(finish(1, Ok(())), Err(Unavailable));
        assert_eq!(finish(2, Ok(())), Err(Unavailable));
        assert_eq!(finish(-1, Ok(())), Err(Rejected));
        assert_eq!(finish::<()>(1, Err(Rejected)), Err(Rejected));
    }

    #[test]
    fn target_is_borrowed_once_and_duplicate_or_invalid_results_fail() {
        let name = b"srv.example";
        let mut response: Answers<Service> = Ok(None);
        let output = ptr::from_mut(&mut response).cast();
        // SAFETY: invoke the SDK sink with stack-owned output and a live host.
        unsafe {
            target(output, name.as_ptr(), name.len(), 4571);
            assert_eq!(response, Ok(Some(("srv.example".into(), 4571))));
            target(output, name.as_ptr(), name.len(), 4571);
            assert_eq!(response, Err(Rejected));
            response = Ok(None);
            let output = ptr::from_mut(&mut response).cast();
            target(output, name.as_ptr(), name.len(), 0);
            assert_eq!(response, Err(Rejected));
            assert_eq!(copy_text(ptr::null(), 1), Err(Rejected));
            assert_eq!(copy_text(name.as_ptr(), 0), Err(Rejected));
            assert_eq!(copy_text(name.as_ptr(), 256), Err(Rejected));
            assert_eq!(copy_text([255].as_ptr(), 1), Err(Rejected));
        }
    }

    #[test]
    fn malformed_address_rejects_the_whole_answer() {
        let mut response: Answers<Vec<IpAddr>> = Ok(vec![]);
        let output = ptr::from_mut(&mut response).cast();
        for row in [
            "[::1]:4569",
            "127.0.0.1:4569",
            "host:4569",
            "127.0.0.2:4569",
        ] {
            // SAFETY: each row stays valid until its address callback returns.
            unsafe { address(output, row.as_ptr(), row.len()) };
        }
        assert_eq!(response, Err(Rejected));
    }
}
