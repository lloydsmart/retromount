//! A literal client exercises the independently built executable. All framing,
//! payload lengths and field offsets here are independent of the protocol crate.
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

#[test]
fn literal_client_reads_raw_bytes_after_ready() {
    let mut process = Command::new(env!("CARGO_BIN_EXE_retromount-fixture-provider"))
        .arg("--serve")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let input = process.stdin.take().unwrap();
    let out = process.stdout.take().unwrap();
    let (done, wait) = mpsc::channel();
    std::thread::scope(|scope| {
        let wire = scope.spawn(move || {
            exercise(input, out);
            done.send(()).unwrap();
        });
        if wait.recv_timeout(Duration::from_secs(5)).is_err() {
            let _ = process.kill();
        }
        let status = process.wait().unwrap();
        wire.join().unwrap();
        assert!(status.success());
    });
}

fn exercise(mut input: impl Write, mut out: impl Read) {
    let hello = br#"{"type":"hello","generation":42,"protocol":2,
        "limits":{"control_bytes":32768,"in_flight":2}}"#;
    input
        .write_all(&(hello.len() as u32).to_be_bytes())
        .unwrap();
    input.write_all(hello).unwrap();
    let mut n = [0; 4];
    out.read_exact(&mut n).unwrap();
    let size = u32::from_be_bytes(n);
    assert!((1..=65536).contains(&size));
    let mut ready = vec![0; size as usize];
    out.read_exact(&mut ready).unwrap();
    let ready: serde_json::Value = serde_json::from_slice(&ready).unwrap();
    let ad = &ready["advertisement"];
    assert_eq!(
        ad["runtime_operations"],
        serde_json::json!(["brokered_reads", "complete_set", "render_file"])
    );
    let wrap = ad["provider"]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["id"] == "fixture.retromount.inline-bytes/wrap")
        .unwrap();
    assert_eq!(wrap["signature"]["input"]["kind"], "bytes");
    assert_eq!(
        wrap["signature"]["output"],
        serde_json::json!({"kind":"representation","contract":{"id":"fixture.wrapped-bytes","major":1},"shape":"file"})
    );
    let export = br#"{"op":"export","operation":"fixture.retromount.inline-bytes/source",
        "maximum":4294967808,"mode":"random_access","offers":[]}"#;
    let requests: &[(&[u8], u8)] = &[
        (export, 2),
        (br#"{"op":"open","export":1,"mode":"random_access"}"#, 2),
        (
            br#"{"op":"read","lease":2,"offset":4294967550,"count":4}"#,
            4,
        ),
        (br#"{"op":"release_lease","lease":2}"#, 2),
        (br#"{"op":"release_export","export":1}"#, 2),
        (br#"{"op":"render","artifact":{"operation":"fixture.retromount.inline-bytes/wrap-set",
        "reservation":{"shape":"atomic_set","contract":{"id":"fixture.split-set","major":1},"stem":"X","primary":"X.m3u","primary_role":"index"},
        "view":{"kind":"bytes"},"extents":[{"role":{"kind":"content"},"offer":{"length":9,"mode":"replay"}}],"references":[]}}"#,2),
    ];
    for (index, &(body, kind)) in requests.iter().enumerate() {
        let id = index as u64 + 1;
        let mut header = [0; 25];
        header[0] = 1;
        header[1..9].copy_from_slice(&42u64.to_be_bytes());
        header[9..17].copy_from_slice(&id.to_be_bytes());
        header[21..25].copy_from_slice(&(body.len() as u32).to_be_bytes());
        for fragment in header.chunks(2).chain(body.chunks(3)) {
            input.write_all(fragment).unwrap();
        }
        let mut reply = [0; 25];
        out.read_exact(&mut reply).unwrap();
        assert_eq!(reply[0], kind);
        assert_eq!(&reply[1..21], &header[1..21]);
        let n = u32::from_be_bytes(reply[21..].try_into().unwrap());
        assert!(n <= 32768);
        let mut payload = vec![0; n as usize];
        out.read_exact(&mut payload).unwrap();
        if kind == 4 {
            assert_eq!(payload, [254, 255, 0, 1]);
        } else {
            let json: serde_json::Value = serde_json::from_slice(&payload).unwrap();
            if index == 5 {
                assert_eq!(
                    json["members"][1]["backing"],
                    serde_json::json!({"kind":"slice","offer":0,"offset":4,"length":5})
                );
                assert_eq!(
                    json["members"][2]["references"],
                    serde_json::json!(["a", "b"])
                );
            }
            assert_eq!(
                json["result"],
                ["exported", "opened", "", "released", "released", "rendered"][index]
            );
        }
    }
}
