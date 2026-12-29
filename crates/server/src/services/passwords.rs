//! Passwords and PINs, stored as bcrypt hashes either server can check.

use std::sync::LazyLock;

use tokio::sync::Semaphore;

use crate::http::reply::Stop;

/// 2^10 rounds, about 50 ms of one core: what Node stored, and what makes a
/// stolen table slow to guess.
const COST: u32 = 10;
/// The length of every bcrypt hash. Anything else in the column matches nothing.
const LENGTH: usize = 60;
/// Checked against when there is nothing to check, so that the time an answer
/// takes does not tell whether the account exists.
const NOBODY: &str = "$2b$10$JIuf8WbA.Ni58wGtmscGveaFfGo.9Jf.uSS7PNgdHJd3w3/Aun8Na";

/// No more hashes at once than cores: more would only make each other wait, and
/// take turns with the threads that answer everyone else.
static CORES: LazyLock<Semaphore> =
    LazyLock::new(|| Semaphore::new(std::thread::available_parallelism().map_or(1, usize::from)));

/// Runs work of tens of milliseconds away from the threads that serve requests.
async fn apart<T: Send + 'static>(
    work: impl FnOnce() -> bcrypt::BcryptResult<T> + Send + 'static,
) -> Result<T, Stop> {
    let failed = |cause: &dyn std::fmt::Display| Stop::Unexpected(format!("bcrypt: {cause}"));
    let _core = CORES.acquire().await.map_err(|cause| failed(&cause))?;
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(|cause| failed(&cause))?
        .map_err(|cause| failed(&cause))
}

/// `bcrypt.hash(password, 10)`.
pub async fn hash(password: &str) -> Result<String, Stop> {
    let password = password.to_owned();
    apart(move || bcrypt::hash(password, COST)).await
}

/// `bcrypt.compare(password, stored)`.
pub async fn matches(password: &str, stored: &str) -> Result<bool, Stop> {
    if stored.len() != LENGTH {
        return Ok(false);
    }
    let (password, stored) = (password.to_owned(), stored.to_owned());
    apart(move || bcrypt::verify(password, &stored)).await
}

/// Takes as long as [`matches`].
pub async fn match_nobody() -> Result<(), Stop> {
    matches("0000", NOBODY).await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn hashes_are_the_ones_node_makes_and_reads() {
        // From bcryptjs 3.0.3 and, `$2a$`, from 2.4.3: older accounts have it.
        for stored in [
            "$2b$04$LWdndCH7v791/DhsqIMJt.vuLAxZNfpm9W7Ty3TCrkzsKFqwfIUOK",
            "$2a$04$udf6tKEYYTBg478Nlq7nq.eMXQckzAaec8x8tGAejCrBG7Knl6ONi",
        ] {
            assert!(matches("Zorro 🦊 123", stored).await.unwrap(), "{stored}");
            assert!(!matches("other", stored).await.unwrap(), "{stored}");
        }
        let made = hash("Contraseña 🦊").await.unwrap();
        assert!(made.starts_with("$2b$10$") && made.len() == LENGTH);
        assert!(matches("Contraseña 🦊", &made).await.unwrap());
        assert!(!matches("0000", "too short").await.unwrap());
        assert!(matches("0000", &"x".repeat(LENGTH)).await.is_err());
    }

    #[tokio::test]
    async fn only_the_first_72_bytes_count() {
        let long = "x".repeat(72);
        let made = hash(&format!("{long}one")).await.unwrap();
        assert!(matches(&format!("{long}two"), &made).await.unwrap());
        assert!(!matches(&long[1..], &made).await.unwrap());
    }
}
