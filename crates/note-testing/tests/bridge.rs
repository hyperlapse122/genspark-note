use note_bridge::{Bridge, BridgeError};
use note_testing::TestDevice;
use serde_json::Value;

fn json(value: String) -> Value {
    serde_json::from_str(&value).expect("expected a JSON response")
}

#[test]
fn bridge_exposes_gatt_and_controls_the_host_device() {
    let device = TestDevice::new().unwrap();
    let bridge = Bridge::new(
        device.url().replace("127.0.0.1", "localhost"),
        device.token(),
    )
    .unwrap();

    let found = bridge.scan(100).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "SecondBrain Note");
    assert_eq!(
        found[0].manufacturer,
        b"602\x02\0\0\0\0\x01GSPKHW\x40\xd2\x46\0\0\x18A1NV"
    );
    assert_eq!(bridge.connect(found[0].handle.clone()).unwrap(), 514);
    assert!(bridge.info().unwrap().contains("EMU-0001"));
    assert_eq!(bridge.battery(), Some(87));
    assert_eq!(bridge.receive(10).unwrap(), None);

    // An invalid application key elicits a GATT notification without any test keys.
    bridge.write(b"*APP#appkey#bad#".to_vec()).unwrap();
    assert_eq!(
        bridge.receive(1000).unwrap().as_deref(),
        Some(&b"*DEV#appkey#1#"[..])
    );

    assert_eq!(
        json(bridge.control(r#"{"battery":35}"#.into()))["battery"],
        35
    );
    assert_eq!(json(device.status())["battery"], 35);
    assert_eq!(
        json(device.control(r#"{"battery":42}"#.into()))["battery"],
        42
    );
    assert_eq!(bridge.battery(), Some(42));
    assert_eq!(json(bridge.status())["battery"], 42);

    let events = json(bridge.events(0));
    let cursor = events.as_array().unwrap().last().unwrap()["seq"]
        .as_u64()
        .unwrap();
    assert!(json(bridge.events(cursor)).as_array().unwrap().is_empty());
    assert!(json(device.control(r#"{"dropLink":true}"#.into()))["error"].is_null());
    assert_eq!(bridge.receive(1000), Err(BridgeError::Connection));
    let events = json(bridge.events(cursor));
    assert_eq!(events[0]["kind"], "disconnected");
    assert_eq!(events[0]["seq"], cursor + 1);
    assert_eq!(bridge.connect(found[0].handle.clone()).unwrap(), 514);
    bridge.disconnect();
    assert_eq!(json(device.status())["link"], "none");

    device.shutdown();
    device.shutdown();
    assert!(json(bridge.status())["error"].is_string());
    assert!(bridge.scan(20).is_err());
}

#[test]
fn sessions_are_isolated_and_tokens_stay_out_of_errors() {
    let first = TestDevice::new().unwrap();
    let second = TestDevice::new().unwrap();
    let token = first.token();
    assert_ne!(token, second.token());
    assert_ne!(first.url(), second.url());

    let unauthorized = Bridge::new(second.url(), token.clone()).unwrap();
    let error = unauthorized.scan(10).expect_err("wrong token was accepted");
    assert_eq!(error, BridgeError::Connection);
    assert!(!error.to_string().contains(&token));
    let response = unauthorized.control(r#"{"battery":35}"#.into());
    assert!(!response.contains(&token));
    assert!(json(response)["error"].is_string());
    assert!(json(unauthorized.events(0))["error"].is_string());
    assert_eq!(json(second.status())["battery"], 87);

    assert_eq!(
        json(first.control(r#"{"battery":72}"#.into()))["battery"],
        72
    );
    let bridge = Bridge::new(first.url(), token).unwrap();
    let address = first
        .url()
        .trim_start_matches("ws://")
        .trim_end_matches('/')
        .to_owned();
    drop(first);
    assert!(std::net::TcpStream::connect(address).is_err());
    assert!(bridge.scan(10).is_err());
    assert_eq!(json(second.status())["battery"], 87);
}

#[test]
fn rejects_nonlocal_or_credential_bearing_urls() {
    let token = "test-token-0123456789";
    for url in [
        "ws://example.com/",
        "ws://192.0.2.1/",
        "ws://127.0.0.1@example.com/",
        "ws://example.com@127.0.0.1/",
        "ws://127.0.0.1/?token=secret",
        "ws://127.0.0.1/#secret",
        "wss://127.0.0.1/",
    ] {
        assert!(
            matches!(
                Bridge::new(url.into(), token.into()),
                Err(BridgeError::Connection)
            ),
            "{url}"
        );
    }
}
