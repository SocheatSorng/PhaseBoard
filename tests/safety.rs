//! Project safety rules as tests. A design that breaks one of these fails here first.

use phaseboard::net::{DEFAULT_PORT, bind_addr, is_allowed_host, is_allowed_origin};

#[test]
fn server_only_binds_to_loopback() {
    for port in [DEFAULT_PORT, 1, 65535] {
        assert!(bind_addr(port).ip().is_loopback(), "port {port}");
    }
}

#[test]
fn only_own_host_header_is_allowed() {
    let p = DEFAULT_PORT;
    assert!(is_allowed_host(&format!("127.0.0.1:{p}"), p));
    assert!(is_allowed_host(&format!("LOCALHOST:{p}"), p));

    for bad in [
        format!("evil.example:{p}"),   // DNS rebinding
        format!("127.0.0.1.evil:{p}"), // look-alike
        format!("0.0.0.0:{p}"),
        format!("192.168.1.10:{p}"),
        "127.0.0.1".to_string(), // no port
        format!("127.0.0.1:{}", p + 1),
        String::new(),
    ] {
        assert!(!is_allowed_host(&bad, p), "{bad:?} must be refused");
    }
}

#[test]
fn only_own_origin_is_allowed() {
    let p = DEFAULT_PORT;
    assert!(is_allowed_origin(&format!("http://127.0.0.1:{p}"), p));
    assert!(is_allowed_origin(&format!("http://localhost:{p}"), p));

    for bad in [
        "null".to_string(),
        format!("https://evil.example:{p}"),
        format!("http://evil.example:{p}"),
        format!("file://127.0.0.1:{p}"),
        format!("http://127.0.0.1:{p}.evil.example"),
    ] {
        assert!(!is_allowed_origin(&bad, p), "{bad:?} must be refused");
    }
}
