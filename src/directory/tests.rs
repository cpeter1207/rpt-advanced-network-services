//! Outbound cases transferred from rust/product/src/directory_tests.rs.
//! No station, accounts, file access, worker activation or real DNS.
use super::*;

fn node(value: &str) -> Destination {
    Destination::parse(value.into()).unwrap()
}

struct Directory {
    srv: Result<Option<(String, u16)>, BackendError>,
    addresses: Result<Vec<IpAddr>, BackendError>,
}

impl Backend for Directory {
    fn srv(&self, service: &str) -> Result<Option<(String, u16)>, BackendError> {
        assert_eq!(service, "_iax._udp.123.nodes.allstarlink.org");
        self.srv.clone()
    }

    fn addresses(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, BackendError> {
        assert!(host == "123.nodes.allstarlink.org" || host == "srv.example");
        assert!(port == 4569 || port == 4571 || port == 0);
        self.addresses.clone()
    }
}

fn backend() -> Directory {
    Directory {
        srv: Ok(None),
        addresses: Ok(vec![]),
    }
}

fn selection(method: u32) -> RouteSnapshot<'static> {
    RouteSnapshot {
        registered: None,
        method: LookupMethod::try_from(method).unwrap(),
        external: External::Record(Ok(Some("radio@192.0.2.1/123,192.0.2.1"))),
    }
}

#[test]
fn managed_directory_uses_json_rows_before_the_external_feed() {
    let uploaded = "\u{feff}[extnodes]\r\n; fixture\r\n123 = radio@uploaded:4569/123,192.0.2.1\n";
    let mut directory = selection(0);
    directory.external = External::Contents(uploaded);
    let row = StaticNode {
        node: "123",
        host: "2001:db8::2",
        port: NonZeroU16::new(4570).unwrap(),
    };
    for method in 0..=2 {
        directory.method = LookupMethod::try_from(method).unwrap();
        directory.registered = Some(row);
        assert_eq!(
            directory.outbound_endpoint(&backend(), &node("123")),
            Ok("[2001:db8::2]:4570".parse().unwrap())
        );
    }
    for host in ["", "user@host", "srv.example:0", "srv.example:4571"] {
        directory.registered = Some(StaticNode { host, ..row });
        assert_eq!(
            directory.outbound_endpoint(&backend(), &node("123")),
            Err(DirectoryError::InvalidRecord)
        );
    }
    directory.registered = Some(StaticNode {
        node: "0123",
        ..row
    });
    assert_eq!(
        directory.outbound_endpoint(&backend(), &node("123")),
        Err(DirectoryError::InvalidRecord)
    );
    directory.registered = Some(StaticNode {
        host: "srv.example",
        port: NonZeroU16::new(4571).unwrap(),
        ..row
    });
    let mut peers = backend();
    peers.addresses = Ok(vec!["192.0.2.1".parse().unwrap()]);
    assert_eq!(
        directory.outbound_endpoint(&peers, &node("123")),
        Ok("192.0.2.1:4571".parse().unwrap())
    );
}

#[test]
fn authoritative_static_records_never_fall_back() {
    let mut directory = selection(2);
    for record in [
        "missing-separator",
        "wrong@host/123,192.0.2.1",
        "radio@/123,192.0.2.1",
        "radio@host/999,192.0.2.1",
        "radio@ho st/123,192.0.2.1",
        "radio@host\0/123,192.0.2.1",
        "radio@host/123,hostname",
        "radio@host/123,192.0.2.1 ",
        "radio@host/123,192.0.2.1,192.0.2.2",
    ] {
        directory.external = External::Record(Ok(Some(record)));
        assert_eq!(
            directory.outbound_endpoint(&backend(), &node("123")),
            Err(DirectoryError::InvalidRecord)
        );
    }
    assert_eq!(
        LookupMethod::try_from(3).err(),
        Some(DirectoryError::InvalidRecord)
    );
}

#[test]
fn managed_outbound_directory_resolves_numeric_and_named_endpoints() {
    let mut directory = selection(2);
    let mut hosts = backend();
    let source: IpAddr = "192.0.2.1".parse().unwrap();
    let ipv6: IpAddr = "2001:db8::3".parse().unwrap();
    hosts.addresses = Ok(vec![ipv6, source]);
    for (authority, expected) in [
        ("[2001:db8::2]", "[2001:db8::2]:4569"),
        ("[2001:db8::2]:4571", "[2001:db8::2]:4571"),
        ("2001:db8::2", "[2001:db8::2]:4569"),
        ("192.0.2.1", "192.0.2.1:4569"),
        ("[192.0.2.1]", "192.0.2.1:4569"),
        ("192.0.2.1.", "192.0.2.1:4569"),
        ("srv.example:4571", "[2001:db8::3]:4571"),
        ("srv.example", "[2001:db8::3]:4569"),
    ] {
        let feed = format!("[extnodes]\n123 = radio@{authority}/123,{source}\n");
        let selected = RouteSnapshot {
            external: External::Contents(&feed),
            ..directory
        };
        assert_eq!(
            selected.outbound_endpoint(&hosts, &node("123")),
            Ok(expected.parse().unwrap())
        );
    }
    for authority in [
        "srv.example:0",
        "192.0.2.1:0",
        "[2001:db8::2]:0",
        "srv.example/",
        "a@b",
        "a\\b",
        "a?b",
        "a#b",
        "host:99999",
        "%zz.invalid",
        ":4569",
    ] {
        let record = format!("radio@{authority}/123,{source}");
        let selected = RouteSnapshot {
            external: External::Record(Ok(Some(&record))),
            ..directory
        };
        assert_eq!(
            selected.outbound_endpoint(&hosts, &node("123")),
            Err(DirectoryError::InvalidRecord)
        );
    }
    directory.external = External::Record(Ok(Some("radio@srv.example:4571/123,::1")));
    assert_eq!(
        directory.outbound_endpoint(&backend(), &node("123")),
        Err(DirectoryError::NotFound)
    );
    hosts.addresses = Err(BackendError::Unavailable);
    assert_eq!(
        directory.outbound_endpoint(&hosts, &node("123")),
        Err(DirectoryError::DnsFailed)
    );
}

#[test]
fn dns_precedence_uses_srv_port_first_address_and_ipv6() {
    let mut directory = selection(0);
    directory.external = External::Record(Err(BackendError::Rejected));
    let mut dns = backend();
    dns.srv = Ok(Some(("srv.example".into(), 4571)));
    dns.addresses = Ok(vec![
        "192.0.2.2".parse().unwrap(),
        "192.0.2.1".parse().unwrap(),
    ]);
    assert_eq!(
        directory.outbound_endpoint(&dns, &node("123")),
        Ok("192.0.2.2:4571".parse().unwrap())
    );
    dns.srv = Ok(None);
    dns.addresses = Ok(vec!["2001:db8::1".parse().unwrap()]);
    assert_eq!(
        directory.outbound_endpoint(&dns, &node("123")),
        Ok("[2001:db8::1]:4569".parse().unwrap())
    );
    dns.srv = Ok(Some(("srv.example".into(), 0)));
    assert_eq!(
        directory.outbound_endpoint(&dns, &node("123")),
        Err(DirectoryError::InvalidRecord)
    );
}

#[test]
fn backend_error_translation_preserves_dns_fallback_and_diagnostics() {
    for method in 0..=2 {
        let directory = selection(method);
        let mut dns = backend();
        let fallback = Ok("192.0.2.1:4569".parse().unwrap());
        assert_eq!(
            directory.outbound_endpoint(&dns, &node("123")),
            if method == 1 {
                Err(DirectoryError::NotFound)
            } else {
                fallback
            }
        );
        for error in [BackendError::Rejected, BackendError::Unavailable] {
            let expected = match (method, error) {
                (2, _) | (0, BackendError::Unavailable) => fallback,
                (_, BackendError::Rejected) => Err(DirectoryError::InvalidRecord),
                _ => Err(DirectoryError::DnsFailed),
            };
            dns.srv = Err(error);
            assert_eq!(directory.outbound_endpoint(&dns, &node("123")), expected);
            dns.srv = Ok(None);
            dns.addresses = Err(error);
            assert_eq!(directory.outbound_endpoint(&dns, &node("123")), expected);
            dns.addresses = Ok(vec![]);
        }
    }
    for outcome in [Err(BackendError::Unavailable), Err(BackendError::Rejected)] {
        let directory = RouteSnapshot {
            external: External::Record(outcome),
            ..selection(2)
        };
        assert_eq!(
            directory.outbound_endpoint(&backend(), &node("123")),
            Err(DirectoryError::InvalidRecord)
        );
    }
    let absent = RouteSnapshot {
        external: External::Record(Ok(None)),
        ..selection(2)
    };
    assert_eq!(
        absent.outbound_endpoint(&backend(), &node("123")),
        Err(DirectoryError::NotFound)
    );
}

#[test]
fn first_exact_feed_match_is_authoritative() {
    let feed = concat!(
        "\u{feff}[other]\r\n123=wrong\r\n[extnodes]\r\n\r\n; ignored\r\n# note\r\n",
        "[unfinished\r\njunk\r\n0123=wrong\r\n123 = radio@192.0.2.4/123,::ffff:192.0.2.4\r\n",
        "124=radio@192.0.2.1/125,192.0.2.1\r\n",
        "123=wrong\r\n[other]\r\n999=wrong",
    );
    let directory = RouteSnapshot {
        external: External::Contents(feed),
        ..selection(2)
    };
    assert_eq!(
        directory.outbound_endpoint(&backend(), &node("123")),
        Ok("192.0.2.4:4569".parse().unwrap())
    );
    assert_eq!(
        directory.outbound_endpoint(&backend(), &node("124")),
        Err(DirectoryError::InvalidRecord)
    );
    assert_eq!(
        directory.outbound_endpoint(&backend(), &node("999")),
        Err(DirectoryError::NotFound)
    );
    assert_eq!(
        directory.outbound_endpoint(&backend(), &node("0123")),
        Err(DirectoryError::InvalidRecord)
    );
}

#[test]
fn managed_number_uses_account_dns_without_a_generic_iax_client() {
    struct NodeDirectory;
    impl Backend for NodeDirectory {
        fn srv(&self, service: &str) -> Result<Option<(String, u16)>, BackendError> {
            assert_eq!(service, "_iax._udp.55553.nodes.allstarlink.org");
            Ok(None)
        }

        fn addresses(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, BackendError> {
            assert_eq!((host, port), ("55553.nodes.allstarlink.org", 4569));
            Ok(vec![IpAddr::from([192, 0, 2, 25])])
        }
    }

    let destination = Destination::parse("55553".into()).unwrap();
    let routes = RouteSnapshot {
        method: LookupMethod::Dns,
        registered: None,
        external: External::Record(Ok(None)),
    };
    assert_eq!(
        routes.outbound_endpoint(&NodeDirectory, &destination),
        Ok("192.0.2.25:4569".parse().unwrap())
    );
    assert_eq!(destination.as_str(), "55553");
}

#[test]
fn the_gateway_selects_static_upload_and_file_by_exact_number() {
    let peers = backend();
    let entries = BTreeMap::from([(
        "005".to_string(),
        RegisteredTarget {
            host: "192.0.2.7".into(),
            port: NonZeroU16::new(4570).unwrap(),
        },
    )]);
    let mut account = AccountDirectory {
        backend: &peers,
        method: LookupMethod::File,
        registered: &entries,
        upload: Some("[extnodes]\n5=radio@192.0.2.8/5,192.0.2.8"),
        file: Ok(Some("[extnodes]\n5=radio@192.0.2.9/5,192.0.2.9")),
    };
    let static_node = node("005");
    let remote = node("5");
    assert_eq!(
        account.lookup(&static_node),
        Ok("192.0.2.7:4570".parse().unwrap())
    );
    assert_eq!(
        account.lookup(&remote),
        Ok("192.0.2.8:4569".parse().unwrap())
    );
    account.upload = Some("");
    assert_eq!(account.lookup(&remote), Err(DirectoryError::NotFound));
    account.upload = None;
    assert_eq!(
        account.lookup(&remote),
        Ok("192.0.2.9:4569".parse().unwrap())
    );
    account.file = Ok(None);
    assert_eq!(account.lookup(&remote), Err(DirectoryError::NotFound));
    account.file = Err(BackendError::Unavailable);
    assert_eq!(account.lookup(&remote), Err(DirectoryError::InvalidRecord));
    assert_eq!(
        account.lookup(&static_node),
        Ok("192.0.2.7:4570".parse().unwrap())
    );
}

#[test]
fn dns_authority_controls_permission_to_request_the_file() {
    let registered = BTreeMap::new();
    let destination = node("123");
    let mut dns = backend();
    let before = |resolver: &Directory, method| {
        AccountDirectory {
            backend: resolver,
            method,
            registered: &registered,
            upload: None,
            file: Ok(None),
        }
        .before_file(&destination)
    };
    let both = LookupMethod::Both;
    let only = LookupMethod::Dns;
    assert_eq!(before(&dns, both), Ok(None));
    assert_eq!(before(&dns, only), Err(DirectoryError::NotFound));

    dns.addresses = Err(BackendError::Unavailable);
    assert_eq!(before(&dns, both), Ok(None));
    assert_eq!(before(&dns, only), Err(DirectoryError::DnsFailed));

    dns.addresses = Err(BackendError::Rejected);
    assert_eq!(before(&dns, both), Err(DirectoryError::InvalidRecord));

    dns.addresses = Ok(vec![IpAddr::from([127, 0, 0, 1])]);
    let hit = Ok(Some("127.0.0.1:4569".parse().unwrap()));
    assert_eq!(before(&dns, both), hit);
    assert_eq!(before(&dns, only), hit);
    assert_eq!(before(&dns, LookupMethod::File), Ok(None));
}
