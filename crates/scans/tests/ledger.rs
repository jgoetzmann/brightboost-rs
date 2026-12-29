//! `port/routes.toml` lists what the built Node server serves.
use brightboost_parity::ledger::{Ledger, live_router};
use brightboost_scans::root;

#[test]
fn the_ledger_can_be_read_and_counts_every_endpoint_once() {
    let ledger = Ledger::load(&root()).unwrap();
    let mut keys: Vec<String> = ledger.routes.iter().map(|r| r.key()).collect();
    let count = keys.len();
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), count);
    for route in &ledger.routes {
        assert!(
            ["node", "rust"].contains(&route.state.as_str()),
            "{}",
            route.key()
        );
        assert!([2, 3].contains(&route.step), "{}", route.key());
    }
}

#[test]
#[ignore = "needs the Node server and its packages (`cargo bright node`); parity.yml runs it"]
fn the_ledger_matches_the_live_router() {
    let node_root =
        std::env::var("BB_NODE_ROOT").map_or_else(|_| root().join("target/node-final"), Into::into);
    let live = live_router(&root(), &node_root).unwrap();
    let ledger = Ledger::load(&root()).unwrap();
    assert_eq!(ledger.check_against(&live), Vec::<String>::new());

    // Each planted slip is reported, by name.
    let mut missing = ledger.clone();
    let gone = missing.routes.remove(7);
    assert!(
        missing
            .check_against(&live)
            .iter()
            .any(|p| p.contains(&gone.key()))
    );

    let mut extra = ledger.clone();
    let mut invented = extra.routes[7].clone();
    invented.path = "/api/invented".into();
    extra.routes.push(invented);
    let report = extra.check_against(&live);
    assert!(
        report
            .iter()
            .any(|p| p.contains("/api/invented") && p.contains("not served"))
    );

    let mut open = ledger.clone();
    let guarded = open.routes.iter_mut().find(|r| r.auth == "admin").unwrap();
    guarded.auth = "none".into();
    let key = guarded.key();
    assert!(
        open.check_against(&live)
            .iter()
            .any(|p| p.contains(&key) && p.contains("admin"))
    );

    let mut unlimited = ledger.clone();
    let limited = unlimited
        .routes
        .iter_mut()
        .find(|r| r.limiters.len() > 1)
        .unwrap();
    limited.limiters.pop();
    let key = limited.key();
    assert!(
        unlimited
            .check_against(&live)
            .iter()
            .any(|p| p.contains(&key))
    );

    let mut order = ledger;
    order.routes.swap(3, 4);
    assert!(!order.check_against(&live).is_empty());
}
