//! Exercise the packaged dial worker on private loopback without a live account.
use super::*;

fn prepare_number(routes: &[u8]) -> (Child, UnixStream, Value) {
    let (child, mut station, grant) = negotiate_with_role(&["--dial-only"]);
    let mut request = prepare(&grant, 4569);
    request["op"] = json!("prepare_number");
    request["route_bytes"] = json!(routes.len());
    request["account"]
        .as_object_mut()
        .unwrap()
        .remove("registrar");
    request["account"]["codecs"] = json!(["ulaw"]);
    command(&mut station, request);
    for frame in routes.chunks(8192) {
        send(&mut station, frame);
    }
    (child, station, grant)
}

fn account(port: u16) -> (Child, UnixStream, Value) {
    // Exercise fragmentation with an upload which must lose to a static key.
    let rows = json!({
        "method":2, "registered":{"55553":{"host":"127.0.0.1","port":port}},
        "contents":format!(";{}\n[extnodes]\n55553=bad", "x".repeat(8300)),
        "file_available":false
    });
    selected_account(rows)
}

fn selected_account(rows: Value) -> (Child, UnixStream, Value) {
    let (worker, mut control, grant) = prepare_number(&serde_json::to_vec(&rows).unwrap());
    assert_eq!(
        receive(&mut control),
        json!({"grant":grant,"state":"prepared"})
    );
    command(&mut control, json!({"op":"activate","grant":grant}));
    assert_eq!(
        receive(&mut control),
        json!({"state":"active","grant":grant,"registration":"off"})
    );
    (worker, control, grant)
}

fn number_request(grant: &Value, number: &str) -> Value {
    json!({"grant":grant,"op":{"dial":{
        "endpoint":Uuid::new_v4(),"sequence":1,"destination":number,
        "expires":now_ns()+7_000_000_000u64,"jitter_ms":[20,40,100],
        "lease":"supervised","events":"asl-v2","text":"asl-radio-ingress-v1"
    }}})
}

fn resolve(station: &mut UnixStream, grant: &Value, number: &str) -> Value {
    let body = number_request(grant, number);
    let endpoint = &body["op"]["dial"]["endpoint"];
    command(station, body.clone());
    assert_eq!(
        receive(station),
        json!({"state":"resolved","grant":grant,"endpoint":endpoint,"sequence":1})
    );
    json!({"grant":grant,"op":{"confirm_route":{"endpoint":endpoint,"sequence":1}}})
}

fn capture() -> UdpSocket {
    let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
    udp.set_nonblocking(true).unwrap();
    udp
}

fn quiet(udp: &UdpSocket) {
    assert_eq!(
        udp.recv(&mut [0; 1500]).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn number_dial_rejects_station_supplied_targets_and_unselected_nodes() {
    let udp = capture();
    let port = udp.local_addr().unwrap().port();
    for attempt in ["address", "uri", "unlisted"] {
        let (worker, mut station, grant) = account(port);
        let mut request = number_request(&grant, "55553");
        let dial = &mut request["op"]["dial"];
        match attempt {
            "address" => dial["address"] = json!(udp.local_addr().unwrap()),
            "uri" => dial["destination"] = json!("radio@127.0.0.1/55553"),
            _ => dial["destination"] = json!("055553"),
        }
        command(&mut station, request);
        if attempt == "unlisted" {
            assert_eq!(receive(&mut station)["state"], "refused");
            command(&mut station, json!({"op":"withdraw","grant":grant}));
            assert_eq!(receive(&mut station)["state"], "withdrawn");
        }
        finish(worker, attempt == "unlisted");
        quiet(&udp);
    }
}

#[test]
fn number_dial_lost_or_stale_confirmation_cannot_originate() {
    let udp = capture();
    for fault in ["closed", "endpoint", "revision", "sequence", "override"] {
        let (worker, mut station, grant) = account(udp.local_addr().unwrap().port());
        let mut proof = resolve(&mut station, &grant, "55553");
        quiet(&udp);
        if fault != "closed" {
            let body = &mut proof["op"]["confirm_route"];
            match fault {
                "endpoint" => body["endpoint"] = json!(Uuid::new_v4()),
                "sequence" => body["sequence"] = json!(2),
                "revision" => proof["grant"]["generation"] = json!(8),
                _ => body["address"] = json!(udp.local_addr().unwrap()),
            }
            command(&mut station, proof);
        }
        drop(station);
        finish(worker, false);
        quiet(&udp);
    }
}

#[test]
fn number_dial_emits_iax_to_the_selected_loopback_peer_after_confirmation() {
    let udp = capture();
    let (worker, control, grant) = account(udp.local_addr().unwrap().port());
    expect_call(worker, control, grant, udp, "55553");
}

#[test]
fn number_grants_never_accept_directory_paths_or_malformed_snapshots() {
    for invalid in [
        r#"[]"#,
        r#"{"method":2,"registered":{},"file_available":false,"registered":{}}"#,
        r#"{"method":2,"registered":{},"file_available":false,"file":"/etc/hosts"}"#,
        r#"{"method":3,"registered":{},"file_available":false}"#,
        r#"{"method":2,"registered":[],"file_available":false}"#,
        r#"{"method":2,"registered":{"7":["127.0.0.1",4569]},"file_available":false}"#,
        r#"{"method":2,"registered":{"7":{"host":"127.0.0.1","port":0}},"file_available":false}"#,
        r#"{"method":2,"registered":{},"contents":"","file_available":true}"#,
        r#"{"method":2,"registered":{},"file_available":true,"file_available":false}"#,
        r#"{"method":2,"registered":{"78A":{"host":"127.0.0.1","port":4569}},"file_available":false}"#,
    ] {
        let (worker, _station, _) = prepare_number(invalid.as_bytes());
        finish(worker, false);
    }
}

#[test]
fn number_dial_requires_matching_confirmation_before_expiry() {
    let udp = capture();
    let (worker, mut control, grant) = account(udp.local_addr().unwrap().port());
    let mut dial = number_request(&grant, "55553");
    let op = &mut dial["op"]["dial"];
    let expires = now_ns() + 500_000_000;
    op["expires"] = json!(expires);
    let endpoint = op["endpoint"].clone();
    command(&mut control, dial);
    assert_eq!(receive(&mut control)["state"], "resolved");
    std::thread::sleep(Duration::from_nanos(expires.saturating_sub(now_ns())));
    assert!(now_ns() >= expires);
    command(
        &mut control,
        json!({"grant":grant,"op":{"confirm_route":{"endpoint":endpoint,"sequence":1}}}),
    );
    finish(worker, false);
    quiet(&udp);
}

#[test]
fn uploaded_directory_uses_the_exact_digits_for_both_lookup_and_signaling() {
    let selected = capture();
    let other = capture();
    let peer = selected.local_addr().unwrap();
    let alias = other.local_addr().unwrap();
    let rows = json!({
        "method":2, "registered":{}, "file_available":false,
        "contents":format!(
            "[extnodes]\n55553=radio@{alias}/55553,127.0.0.1\n055553=radio@{peer}/055553,127.0.0.1\n"
        )
    });
    let (worker, control, grant) = selected_account(rows);
    expect_call(worker, control, grant, selected, "055553");
    quiet(&other);
}

fn expect_call(worker: Child, mut station: UnixStream, grant: Value, udp: UdpSocket, digits: &str) {
    let proof = resolve(&mut station, &grant, digits);
    confirmed_call(worker, station, proof, udp, digits);
}

fn confirmed_call(
    worker: Child,
    mut station: UnixStream,
    proof: Value,
    udp: UdpSocket,
    digits: &str,
) {
    quiet(&udp);
    command(&mut station, proof);
    udp.set_nonblocking(false).unwrap();
    udp.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let mut packet = [0; 1500];
    let size = udp.recv(&mut packet).unwrap();
    drop(station);
    finish(worker, false);

    // IAX2 full frame, IAX NEW. Match the Called Number IE, never a substring
    // of a different number, the calling party or an unrelated header.
    assert!(size >= 12 && packet[0] & 0x80 != 0);
    assert_eq!(&packet[10..12], &[6, 1]);
    let mut fields = &packet[12..size];
    let mut called = None;
    while let [kind, length, rest @ ..] = fields {
        let (value, next) = rest.split_at(usize::from(*length));
        if *kind == 1 {
            assert!(called.replace(value).is_none());
        }
        fields = next;
    }
    assert!(fields.is_empty());
    assert_eq!(called, Some(digits.as_bytes()));
}

#[test]
fn authorized_file_is_requested_only_on_a_miss_and_before_confirmation() {
    let peer = capture();
    let address = peer.local_addr().unwrap();
    let rows = json!({
        "method":2, "registered":{"7":{"host":"127.0.0.1","port":address.port()}},
        "file_available":true
    });
    // A static hit must proceed directly to confirmation on the same profile.
    let (child, control, grant) = selected_account(rows.clone());
    expect_call(child, control, grant, peer, "7");

    let peer = capture();
    let address = peer.local_addr().unwrap();
    let digits = "007";
    let (child, mut control, grant) = selected_account(rows);
    let body = number_request(&grant, digits);
    let endpoint = &body["op"]["dial"]["endpoint"];
    command(&mut control, body.clone());
    assert_eq!(
        receive(&mut control),
        json!({"state":"directory","grant":grant,"endpoint":endpoint,"sequence":1})
    );
    quiet(&peer);
    let text = format!(
        ";{}\n[extnodes]\n007=radio@{address}/007,127.0.0.1\n",
        "z".repeat(8300)
    );
    command(
        &mut control,
        json!({"grant":grant,"op":{"directory":{
            "endpoint":endpoint,"sequence":1,"bytes":text.len()
        }}}),
    );
    for block in text.as_bytes().chunks(8192) {
        send(&mut control, block);
    }
    assert_eq!(
        receive(&mut control),
        json!({"state":"resolved","grant":grant,"endpoint":endpoint,"sequence":1})
    );
    let proof = json!({"grant":grant,"op":{"confirm_route":{"endpoint":endpoint,"sequence":1}}});
    confirmed_call(child, control, proof, peer, digits);
}

fn pending_directory(bytes: usize) -> (Child, UnixStream, Value, Value) {
    let rows = json!({"method":2,"registered":{},"file_available":true});
    let (child, mut control, grant) = selected_account(rows);
    let body = number_request(&grant, "007");
    let endpoint = body["op"]["dial"]["endpoint"].clone();
    command(&mut control, body);
    assert_eq!(
        receive(&mut control),
        json!({"state":"directory","grant":grant,"endpoint":endpoint,"sequence":1})
    );
    command(
        &mut control,
        json!({"grant":grant,"op":{"directory":{
            "endpoint":endpoint,"sequence":1,"bytes":bytes
        }}}),
    );
    (child, control, grant, endpoint)
}

#[test]
fn an_empty_or_undecodable_file_refuses_the_call_without_dropping_the_grant() {
    let peer = capture();
    let address = peer.local_addr().unwrap();
    let mut bad = format!("[extnodes]\n007=radio@{address}/007,127.0.0.1\n").into_bytes();
    bad.push(0xff);
    for bytes in [b"".as_slice(), bad.as_slice()] {
        let (child, mut control, grant, endpoint) = pending_directory(bytes.len());
        if !bytes.is_empty() {
            send(&mut control, bytes);
        }
        assert_eq!(
            receive(&mut control),
            json!({"state":"refused","grant":grant,"endpoint":endpoint,"sequence":1})
        );
        command(&mut control, json!({"op":"withdraw","grant":grant}));
        assert_eq!(receive(&mut control)["state"], "withdrawn");
        finish(child, true);
        quiet(&peer);
    }
}

#[test]
fn a_complete_row_in_an_interrupted_file_cannot_reach_confirmation() {
    let peer = capture();
    let address = peer.local_addr().unwrap();
    let mut first = format!("[extnodes]\n007=radio@{address}/007,127.0.0.1\n;").into_bytes();
    first.resize(8192, b'x');
    let (child, mut control, _, _) = pending_directory(first.len() + 1);
    send(&mut control, &first);
    control.shutdown(std::net::Shutdown::Write).unwrap();
    finish(child, false);
    assert_eq!(control.read(&mut [0; 1]).unwrap(), 0);
    quiet(&peer);
}

#[test]
fn rf_target_check_returns_only_membership_and_never_originates() {
    let udp = capture();
    let routes = json!({"method":2, "registered":{"55553":{"host":"127.0.0.1",
        "port":udp.local_addr().unwrap().port()}},"contents":"", "file_available":false});
    for (number, expected) in [("55553", "verified"), ("055553", "refused")] {
        let (worker, mut station, grant) = prepare_number(&serde_json::to_vec(&routes).unwrap());
        assert_eq!(
            receive(&mut station),
            json!({"grant":grant,"state":"prepared"})
        );
        let endpoint = Uuid::new_v4();
        command(
            &mut station,
            json!({"grant":grant,"op":{"check_target":{
                "endpoint":endpoint,"destination":number,"expires":now_ns()+7_000_000_000u64
            }}}),
        );
        if expected == "verified" {
            assert_eq!(
                receive(&mut station),
                json!({"grant":grant,"endpoint":endpoint,
                "sequence":1,"state":"resolved"})
            );
            command(
                &mut station,
                json!({"grant":grant,"op":{"confirm_route":{
                    "endpoint":endpoint,"sequence":1
                }}}),
            );
        }
        assert_eq!(
            receive(&mut station),
            json!({"grant":grant,"endpoint":endpoint,
            "sequence":1,"state":expected})
        );
        finish(worker, true);
        quiet(&udp);
    }
}

#[test]
fn rf_target_check_rejects_unusable_requests_without_originating() {
    let udp = capture();
    let routes = json!({"method":2,"registered":{"55553":{"host":"127.0.0.1",
        "port":udp.local_addr().unwrap().port()}},"contents":"", "file_available":false});
    for (endpoint, destination, expires) in [
        (Uuid::nil(), "55553", now_ns() + 7_000_000_000),
        (Uuid::new_v4(), "55553", now_ns()),
        (Uuid::new_v4(), "55553", u64::MAX),
        (Uuid::new_v4(), "", now_ns() + 7_000_000_000),
    ] {
        let (worker, mut station, grant) = prepare_number(&serde_json::to_vec(&routes).unwrap());
        assert_eq!(receive(&mut station)["state"], "prepared");
        command(
            &mut station,
            json!({"grant":grant,"op":{"check_target":{
                "endpoint":endpoint,"destination":destination,"expires":expires
            }}}),
        );
        finish(worker, false);
        quiet(&udp);
    }
}

#[test]
fn prepared_listener_declines_a_command_target_check() {
    let (worker, mut station, grant) = negotiate();
    command(&mut station, prepare(&grant, 4569));
    assert_eq!(
        receive(&mut station),
        json!({"grant":grant,"state":"prepared"})
    );
    command(
        &mut station,
        json!({"grant":grant,"op":{"check_target":{
            "endpoint":Uuid::new_v4(),"destination":"55553","expires":now_ns()+7_000_000_000u64
        }}}),
    );
    finish(worker, false);
}
