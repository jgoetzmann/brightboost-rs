//! Which database a job may write to, and which it may empty. `prisma/seedFixtures.cjs`, #700 and
//! #807: a passed gate is no consent to delete, and a local address proves nothing about the data
//! behind it.

use url::Url;

use crate::js;

/// Why a job did not start, and the exit code that says so: 1 for a refusal, 2 when it could not
/// tell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub code: u8,
    pub reason: String,
}

pub const REFUSED: u8 = 1;
pub const COULD_NOT_RUN: u8 = 2;

/// The variables that decide, as they are set.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    pub database_url: Option<String>,
    pub node_env: Option<String>,
    pub allow_production: Option<String>,
    pub reset: Option<String>,
}

impl Settings {
    pub fn from_env() -> Self {
        Self {
            database_url: std::env::var("DATABASE_URL").ok(),
            node_env: std::env::var("NODE_ENV").ok(),
            allow_production: std::env::var("SEED_ALLOW_PRODUCTION").ok(),
            reset: std::env::var("SEED_RESET").ok(),
        }
    }

    fn in_production(&self) -> bool {
        self.node_env.as_deref() == Some("production")
    }

    /// The database the seed may write to, and why it may.
    pub fn gate(&self) -> Result<(&str, &'static str), Refusal> {
        let url = self.database_url.as_deref().unwrap_or_default();
        if js::trim(url).is_empty() {
            return Err(Refusal {
                code: COULD_NOT_RUN,
                reason: "cannot seed: DATABASE_URL is not set. Point it at a local database (see SETUP.md)."
                    .to_owned(),
            });
        }
        if self.allow_production.as_deref() == Some("true") {
            return Ok((
                url,
                "SEED_ALLOW_PRODUCTION=true: the operator overrides the production guard",
            ));
        }
        let found = if self.in_production() {
            "NODE_ENV=production"
        } else if !is_local(url) {
            "DATABASE_URL is not a local database"
        } else {
            return Ok((url, "a local database"));
        };
        Err(Refusal {
            code: REFUSED,
            reason: format!(
                "refusing to seed: {found}. The seed makes demo accounts and rewrites their passwords. Set \
                 SEED_ALLOW_PRODUCTION=true to do that on purpose."
            ),
        })
    }

    /// Whether the seed empties its tables first, and why.
    pub fn wipe(&self) -> (bool, &'static str) {
        let url = self.database_url.as_deref().unwrap_or_default();
        match self.reset.as_deref() {
            Some("true") => return (true, "SEED_RESET=true"),
            Some("false") => return (false, "SEED_RESET=false"),
            _ => {}
        }
        if self.in_production() {
            (false, "NODE_ENV=production")
        } else if !is_local(url) {
            (
                false,
                "DATABASE_URL is not a local database: SEED_ALLOW_PRODUCTION permits writing, never deleting; \
                 SEED_RESET=true wipes on purpose",
            )
        } else if !whole_name(url).is_some_and(|name| is_test_name(&name)) {
            (
                false,
                "the database is not named as a test database: SEED_RESET=true wipes on purpose",
            )
        } else {
            (true, "a local test database, SEED_RESET unset")
        }
    }
}

/// Only this machine's own addresses. What cannot be read is not local.
pub fn is_local(url: &str) -> bool {
    let host = Url::parse(url)
        .ok()
        .and_then(|url| Some(url.host_str()?.to_lowercase()));
    matches!(host.as_deref(), Some("localhost" | "127.0.0.1" | "[::1]"))
}

/// Host and database for a message. Never more: messages are pasted into pull requests.
pub fn describe(url: &str) -> Option<(String, String)> {
    let host = Url::parse(url)
        .ok()?
        .host_str()
        .unwrap_or_default()
        .to_owned();
    let name = whole_name(url)?;
    let first = name.split('/').next().unwrap_or_default();
    Some((host, first.to_owned()))
}

/// Everything after the first slash. A name with another one in it is no test database.
fn whole_name(url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    let name = js::decode_uri_component(url.path().get(1..).unwrap_or_default())?;
    Some(name.into_owned())
}

/// `test`, `tests` or `e2e` as a word of its own: `brightboost_test` is one, `contest` is not.
pub fn is_test_name(name: &str) -> bool {
    !name.contains(['/', '\\'])
        && name
            .to_ascii_lowercase()
            .split(['_', '-'])
            .any(|word| matches!(word, "test" | "tests" | "e2e"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCAL: &str = "postgresql://u:secret@localhost:5432/brightboost";
    const LOCAL_TEST: &str = "postgresql://u:secret@localhost:5432/brightboost_test";
    const REMOTE: &str = "postgresql://u:secret@db.example.supabase.co:5432/postgres";

    fn settings(url: &str, more: &[(&str, &str)]) -> Settings {
        let get = |name| {
            let found = more.iter().find(|(n, _)| *n == name);
            found.map(|(_, value)| (*value).to_owned())
        };
        Settings {
            database_url: Some(url.to_owned()),
            node_env: get("NODE_ENV"),
            allow_production: get("SEED_ALLOW_PRODUCTION"),
            reset: get("SEED_RESET"),
        }
    }

    fn code(url: &str, more: &[(&str, &str)]) -> Option<u8> {
        settings(url, more).gate().err().map(|refusal| refusal.code)
    }

    #[test]
    fn only_a_local_database_is_seeded_without_being_asked() {
        for url in [
            LOCAL,
            LOCAL_TEST,
            "postgresql://u@127.0.0.1/x",
            "postgresql://u@[::1]:5432/x",
        ] {
            assert_eq!(code(url, &[]), None, "{url}");
            assert_eq!(code(url, &[("NODE_ENV", "development")]), None);
            assert_eq!(code(url, &[("NODE_ENV", "production")]), Some(REFUSED));
        }
        for url in [
            REMOTE,
            "postgresql://u@localhost.example.com/x_test",
            "postgresql://u@10.0.0.5/x",
            "not a url",
        ] {
            assert_eq!(code(url, &[]), Some(REFUSED), "{url}");
        }
        for url in ["", "   "] {
            assert_eq!(code(url, &[]), Some(COULD_NOT_RUN));
            let forced = [("SEED_ALLOW_PRODUCTION", "true")];
            assert_eq!(code(url, &forced), Some(COULD_NOT_RUN));
        }
    }

    #[test]
    fn only_the_exact_word_overrides_the_guard() {
        let both = |word| {
            let given = [("SEED_ALLOW_PRODUCTION", word), ("NODE_ENV", "production")];
            code(REMOTE, &given)
        };
        assert_eq!(both("true"), None);
        for word in ["TRUE", "1", "yes", ""] {
            assert_eq!(both(word), Some(REFUSED), "{word}");
        }
    }

    #[test]
    fn no_refusal_repeats_the_password() {
        let refusal = settings(REMOTE, &[]).gate().unwrap_err();
        assert!(!refusal.reason.contains("secret"));
        assert_eq!(
            describe(REMOTE),
            Some(("db.example.supabase.co".into(), "postgres".into()))
        );
        assert_eq!(describe("nonsense"), None);
    }

    #[test]
    fn writing_is_not_deleting() {
        let wipes = |url, more: &[(&str, &str)]| settings(url, more).wipe().0;
        let allowed = ("SEED_ALLOW_PRODUCTION", "true");
        let production = ("NODE_ENV", "production");
        assert!(wipes(LOCAL_TEST, &[]));
        assert!(!wipes(LOCAL_TEST, &[("SEED_RESET", "false")]));
        assert!(!wipes(LOCAL_TEST, &[production]));
        assert!(!wipes(LOCAL_TEST, &[production, allowed]));
        assert!(!wipes(LOCAL, &[]));
        assert!(!wipes(REMOTE, &[allowed]));
        assert!(!wipes("postgresql://u@db.example.com/x_test", &[allowed]));
        assert!(!wipes("nonsense_test", &[]));
        assert!(!wipes(LOCAL, &[("SEED_RESET", "TRUE")]));
        for url in [LOCAL, REMOTE] {
            assert!(wipes(url, &[("SEED_RESET", "true"), production]));
        }
    }

    #[test]
    fn a_test_database_says_so_in_a_word_of_its_name() {
        for (name, is) in [
            ("brightboost_test", true),
            ("test", true),
            ("TESTS-1", true),
            ("e2e_db", true),
            ("contest", false),
            ("latest", false),
            ("testing", false),
            ("brightboost", false),
            ("a/x_test", false),
            ("a\\x_test", false),
            ("", false),
        ] {
            assert_eq!(is_test_name(name), is, "{name}");
        }
        let encoded = settings("postgresql://u@localhost/x%2Fy_test", &[]);
        assert!(!encoded.wipe().0);
        let broken = settings("postgresql://u@localhost/%E0%A4_test", &[]);
        assert!(!broken.wipe().0);
    }
}
