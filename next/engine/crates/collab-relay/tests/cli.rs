use folio_collab_relay::mailbox::{Delivery, Limits, Mailbox};
use std::{fs, path::PathBuf, process::Command};

#[test]
fn operator_can_validate_and_prune_without_serving_traffic() {
    let root = std::env::var_os("FOLIO_USER_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../../../artifacts/collab-c2-20261023/userdata")
        });
    fs::create_dir_all(&root).unwrap();
    let dir = root.join(format!("relay-cli-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let config = dir.join("relay.json");
    fs::write(
        &config,
        br#"{"listen":"127.0.0.1:55888","data_dir":"store","space_bytes":100,"space_entries":10}"#,
    )
    .unwrap();
    let run = |arg| {
        Command::new(env!("CARGO_BIN_EXE_collab-relay"))
            .arg(arg)
            .arg(&config)
            .output()
            .unwrap()
    };
    assert!(run("check-config").status.success());
    let unavailable = run("serve");
    assert!(!unavailable.status.success());
    assert!(
        String::from_utf8_lossy(&unavailable.stderr)
            .contains("authenticated transport is required")
    );
    assert!(!run("prune").status.success());
    let mut m = Mailbox::open(&dir.join("store"), Limits::default()).unwrap();
    m.begin(
        Delivery {
            space: [0; 16],
            sender: [1; 16],
            recipient: [2; 16],
            message: [3; 16],
        },
        1,
        0,
    )
    .unwrap();
    drop(m);
    let out = run("prune");
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("removed: 1"));
    fs::write(
        &config,
        br#"{"listen":"127.0.0.1:51000","data_dir":"","space_bytes":0,"space_entries":1}"#,
    )
    .unwrap();
    assert!(!run("check-config").status.success());
    fs::remove_dir_all(dir).unwrap();
}
