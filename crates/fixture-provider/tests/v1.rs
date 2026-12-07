//! Drive the standalone binary using literal v1 JSON, independently of Rust wire types.
use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

fn exchange(request: Value) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_retromount-fixture-provider"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(request.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn negotiates_v1_and_materializes_bytes() {
    let response = exchange(json!({"type": "get_manifest"}));
    assert_eq!(response["type"], "manifest");
    let manifest = &response["manifest"];
    assert_eq!(
        manifest["protocol_version"],
        json!({"major": 1, "minor": 0})
    );
    assert_eq!(
        manifest["capabilities"],
        json!([{
            "capability_id": "fixture.bytes", "content_type": "Bytes", "priority": 1000,
            "formats": ["Bin"], "features": []
        }])
    );
    let result = exchange(json!({
        "type": "materialize",
        "request": {
            "artifact_id": "sample", "logical_name": "sample.bin",
            "selected_capability_id": manifest["capabilities"][0]["capability_id"],
            "artifact_kind": {"SourceBacked": {"inputs": [{"source": "file:sample", "size": 1}]}},
            "requirements": {
                "content_type": "Bytes", "format": "Bin",
                "required_features": [], "preferred_features": [], "forbidden_features": []
            },
            "context": {"artifact_names": []}
        }
    }));
    assert_eq!(
        result,
        json!({
            "type": "materialized", "response": {"Inline": {"bytes": b"B5 fixture"}}
        })
    );
}
