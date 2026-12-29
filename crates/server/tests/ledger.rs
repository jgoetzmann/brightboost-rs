//! `port/routes.toml` says which routes this server owns, who may call them and
//! what limits them; this compares it with the route table.

use std::path::Path;

use brightboost_parity::ledger::Ledger;
use brightboost_server::auth::Role;
use brightboost_server::config::{Config, Mode};
use brightboost_server::http::limit::{Limiter, Limits};
use brightboost_server::http::route::{Guard, Route};
use brightboost_server::routes;

fn config() -> Config {
    Config {
        mode: Mode::Production,
        ..Config::default()
    }
}

fn limiter_name(limits: &Limits, limiter: &Limiter) -> &'static str {
    let names: [(&Limiter, &str); 16] = [
        (&limits.context, "contextLimiter"),
        (&limits.auth, "authLimiter"),
        (&limits.pathways_register_ip, "pathwaysRegisterIpLimiter"),
        (
            &limits.pathways_register_code,
            "pathwaysRegisterCodeLimiter",
        ),
        (&limits.pathways_login_ip, "pathwaysLoginIpLimiter"),
        (
            &limits.pathways_login_account,
            "pathwaysLoginAccountLimiter",
        ),
        (&limits.home_access_proof, "homeAccessProofLimiter"),
        (&limits.class_discovery, "classDiscoveryLimiter"),
        (&limits.class_login_ip, "classLoginIpLimiter"),
        (&limits.class_login_account, "classLoginAccountLimiter"),
        (&limits.sensitive_ops, "sensitiveOpsLimiter"),
        (&limits.consent_preview, "consentPreviewLimiter"),
        (&limits.creation_create, "creationCreateLimiter"),
        (&limits.creation_update, "creationUpdateLimiter"),
        (
            &limits.creation_encouragement,
            "creationEncouragementLimiter",
        ),
        (&limits.game_action, "gameActionLimiter"),
    ];
    let found = names
        .iter()
        .find(|(known, _)| std::ptr::eq(*known, limiter));
    found.map_or("a limiter without a name", |(_, name)| name)
}

/// The line the ledger has for a route of this server.
fn described(route: &Route, public: bool, limits: &Limits) -> String {
    let mut auth = if public { "none" } else { "optional" };
    // The pipeline applies these two to everything below their mounts.
    let mut limiters = match route.path {
        path if path.starts_with("/api/") => vec!["apiLimiter"],
        "/context" => vec!["contextLimiter"],
        _ => Vec::new(),
    };
    for guard in &route.guards {
        match guard {
            Guard::Auth | Guard::StudentRead(_) if auth == "optional" => auth = "session",
            Guard::Role(Role::Teacher) => auth = "teacher",
            Guard::Role(Role::Student) => auth = "student",
            Guard::Role(Role::Admin) => auth = "admin",
            Guard::Staff => auth = "staff",
            Guard::Limit(limiter, _) => limiters.push(limiter_name(limits, limiter(limits))),
            Guard::LimitEither(_, either, _) => {
                let names = either
                    .iter()
                    .map(|limiter| limiter_name(limits, limiter(limits)));
                limiters.extend(names);
            }
            Guard::Auth | Guard::StudentRead(_) | Guard::Check(_) => {}
        }
    }
    format!("{} {} {auth} {limiters:?}", route.method, route.path)
}

/// The first line on which the two disagree.
fn disagreement(ledger: &Ledger, served: &[String]) -> Option<String> {
    let owned = ledger.routes.iter().filter(|r| r.state == "rust");
    let owned: Vec<String> = owned
        .map(|r| format!("{} {} {} {:?}", r.method, r.path, r.auth, r.limiters))
        .collect();
    let length = owned.len().max(served.len());
    let line = (0..length).find(|i| owned.get(*i) != served.get(*i))?;
    Some(format!(
        "routes.toml: {:?}, the server: {:?}",
        owned.get(line),
        served.get(line)
    ))
}

#[test]
fn the_ledger_and_the_route_table_agree() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let ledger = Ledger::load(&root).expect("port/routes.toml");
    let limits = Limits::new(&config());
    let public = routes::public().into_iter().map(|route| (route, true));
    let private = routes::private().into_iter().map(|route| (route, false));
    // The pipeline answers every preflight before a route is looked for.
    let mut served = vec!["OPTIONS * none []".to_owned()];
    let routes = public.chain(private);
    served.extend(routes.map(|(route, public)| described(&route, public, &limits)));
    assert_eq!(disagreement(&ledger, &served), None);

    // Each planted slip is reported.
    let planted = |slip: fn(&mut Ledger)| {
        let mut ledger = ledger.clone();
        slip(&mut ledger);
        disagreement(&ledger, &served)
    };
    let slips: [fn(&mut Ledger); 3] = [
        |ledger| ledger.routes[1].state = "node".to_owned(),
        |ledger| {
            let teacher = ledger.routes.iter_mut().find(|r| r.auth == "teacher");
            teacher.expect("a teacher's route").auth = "session".to_owned();
        },
        |ledger| {
            let limited = ledger.routes.iter_mut().find(|r| r.path == "/context");
            limited.expect("/context").limiters.clear();
        },
    ];
    for slip in slips {
        assert!(planted(slip).is_some());
    }
}
