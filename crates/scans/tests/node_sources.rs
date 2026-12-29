//! Three files of the Node server stay, because a test asks them what Node did: they are the ones
//! `port/routes.toml` recorded, to the byte. An edit would change what the port is held to.
use std::path::Path;

use brightboost_parity::ledger::{Ledger, blob_hash, blob_hash_of};
use brightboost_scans::root;

/// Where each is, and where it was.
const KEPT: [(&str, &str); 3] = [
    (
        "crates/engine/oracle/node/greatWorkMachines.ts",
        "backend/src/services/greatWorkMachines.ts",
    ),
    (
        "crates/engine/oracle/node/greatWorkCompletion.ts",
        "backend/src/services/greatWorkCompletion.ts",
    ),
    (
        "crates/server/tests/golden/node/mail.ts",
        "backend/src/utils/mail.ts",
    ),
];

#[test]
fn what_we_keep_of_node_is_what_it_ran() {
    let ledger = Ledger::load(&root()).unwrap();
    for (here, there) in KEPT {
        let recorded = &ledger.blobs[there];
        assert_eq!(&blob_hash(&root().join(here)).unwrap(), recorded, "{here}");

        let mut edited = std::fs::read(root().join(here)).unwrap();
        edited.push(b'\n');
        assert_ne!(&blob_hash_of(&edited), recorded, "one more byte");
    }
    // And no other file has come to stay beside them.
    for folder in KEPT.map(|(here, _)| Path::new(here).parent().unwrap()) {
        for file in std::fs::read_dir(root().join(folder)).unwrap() {
            let file = folder.join(file.unwrap().file_name());
            assert!(
                KEPT.iter().any(|(here, _)| Path::new(here) == file),
                "{}: not on the list",
                file.display()
            );
        }
    }
}
