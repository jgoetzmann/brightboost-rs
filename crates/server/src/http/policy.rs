//! `Content-Security-Policy`: what a browser may load and run.

use aws_lc_rs::digest::{SHA256, digest};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;

/// Helmet's, as Node sets it on every answer.
pub const API: &str = "default-src 'self';img-src 'self' data: cdn.gpteng.co api.dicebear.com \
    stub-bucket.s3.amazonaws.com quantumai.google;script-src 'self' cdn.gpteng.co \
    quantumai.google;style-src 'self' 'unsafe-inline';connect-src 'self' \
    cl-quantum-game.appspot.com;object-src 'none';frame-ancestors 'none';base-uri 'self';\
    form-action 'self';upgrade-insecure-requests;font-src 'self' https: data:;\
    script-src-attr 'none'";

/// What the client uses beyond that. Its pages came from nginx, without a policy:
/// a page with Node's starts no Unity game and shows no chosen photo.
const CLIENT: [(&str, &str); 8] = [
    // The Unity games are WebAssembly. This allows no `eval`.
    ("script-src", "'wasm-unsafe-eval'"),
    // Unity plays long sounds from memory.
    ("media-src", "'self' blob: data:"),
    // A chosen photo before it is sent, and one that a profile links to.
    ("img-src", "blob: https:"),
    ("style-src", "https://fonts.googleapis.com"),
    // /qubitgame and /quantum-demo show it.
    ("frame-src", "'self' https://cl-quantum-game.appspot.com"),
    // PostHog in both of its regions: events, and the recorder it loads for staff,
    // which compresses in a worker.
    ("connect-src", "https://*.i.posthog.com"),
    ("script-src", "https://*.i.posthog.com"),
    ("worker-src", "'self' blob:"),
];

/// The policy of the client's pages, which may run these inline scripts.
pub fn client(scripts: &[String]) -> String {
    let hashes = scripts.iter().map(|hash| ("script-src", hash.as_str()));
    let mut directives: Vec<String> = API.split(';').map(str::to_owned).collect();
    for (name, sources) in CLIENT.into_iter().chain(hashes) {
        let known = |d: &&mut String| d.split(' ').next() == Some(name);
        match directives.iter_mut().find(known) {
            Some(directive) => *directive += &format!(" {sources}"),
            None => directives.push(format!("{name} {sources}")),
        }
    }
    directives.join(";")
}

/// The scripts that a page holds itself, as a policy names them. JSON for search
/// engines is no script.
pub fn inline_scripts(page: &str) -> impl Iterator<Item = String> {
    page.split("<script").skip(1).filter_map(|after| {
        let (attributes, rest) = after.split_once('>')?;
        let (text, _) = rest.split_once("</script>")?;
        let runs = !attributes.contains("src=") && !attributes.contains("json");
        let hash = || BASE64_STANDARD.encode(digest(&SHA256, text.as_bytes()));
        (runs && !text.trim().is_empty()).then(|| format!("'sha256-{}'", hash()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clients_policy_is_the_apis_and_more() {
        let policy = client(&["'sha256-a'".to_owned()]);
        let find = |name: &str| {
            let mut all = policy
                .split(';')
                .filter(|d| d.split(' ').next() == Some(name));
            let found = all.next().expect(name);
            assert!(
                all.next().is_none(),
                "a browser reads only the first {name}"
            );
            found
        };
        for directive in API.split(';') {
            let name = directive.split(' ').next().expect("a name");
            assert!(find(name).starts_with(directive), "{directive}");
        }
        let scripts = find("script-src");
        assert!(scripts.ends_with("'wasm-unsafe-eval' https://*.i.posthog.com 'sha256-a'"));
        assert!(!policy.contains("'unsafe-eval'"));
        assert!(!scripts.contains("'unsafe-inline'"));
        assert_eq!(find("worker-src"), "worker-src 'self' blob:");
    }

    #[test]
    fn an_inline_script_is_named_by_what_it_says() {
        let page = r#"<script id="a">alert(1)</script><script src="/x.js">old()</script>
            <script type="application/ld+json">{"a":1}</script><script>
            </script>"#;
        // printf 'alert(1)' | openssl dgst -sha256 -binary | base64
        let hash = "'sha256-bhHHL3z2vDgxUt0W3dWQOrprscmda2Y5pLsLg4GF+pI='";
        assert_eq!(inline_scripts(page).collect::<Vec<_>>(), [hash]);
    }
}
