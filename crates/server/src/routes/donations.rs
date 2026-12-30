//! `backend/src/routes/donations.ts`.

use std::sync::LazyLock;

use aws_lc_rs::{constant_time, digest};
use serde::Serialize;

use super::schemas::TIMESTAMP;
use crate::db::{Date, now_ms};
use crate::http::reply::{Answer, Reply, Typed};
use crate::http::route::{Req, Route, get, post};
use crate::js::{Js, utf16_len};
use crate::js_date::date_ms;
use crate::services::rewards::int;
use crate::zod::{Schema, literal, number, object, string};

/// A shorter shared secret is taken for a mistake, and nobody may report gifts.
const SHORTEST_TOKEN: usize = 32;
const LONGEST_ID: usize = 128;
/// How far ahead of ours the payment provider's clock may be.
const CLOCK_SKEW_MS: i64 = 5 * 60_000;

/// A gift as the nonprofit's payment workflow reports it. A field more, such as
/// a donor's name, is refused rather than kept.
static RECEIPT: LazyLock<Schema> = LazyLock::new(|| {
    let id = || string().trim().min(1).max(LONGEST_ID);
    let cents = || number().int().nonnegative().at_most(i32::MAX.into(), None);
    object([
        ("campaignId", id()),
        ("paymentId", id()),
        ("currency", literal("USD")),
        ("live", literal(true)),
        ("status", literal("paid")),
        ("paidAt", TIMESTAMP.clone()),
        ("paidCents", cents().positive()),
        ("refundedCents", cents()),
    ])
    .strict()
    .refine(
        |gift| {
            let cents = |key| gift.get(key).and_then(Js::as_f64);
            cents("refundedCents") <= cents("paidCents")
        },
        None,
    )
});

pub fn routes() -> Vec<Route> {
    vec![
        get("/api/donations/progress", progress),
        post("/api/donations/receipts", receive),
    ]
}

/// Compares digests, so that the time taken says nothing about the secret.
fn is_token(header: Option<&str>, token: Option<&str>) -> bool {
    let token = token.filter(|token| utf16_len(token) >= SHORTEST_TOKEN);
    let (Some(header), Some(token)) = (header, token) else {
        return false;
    };
    let hash = |text: &str| digest::digest(&digest::SHA256, text.as_bytes());
    let (given, wanted) = (hash(header), hash(&format!("Bearer {token}")));
    constant_time::verify_slices_are_equal(given.as_ref(), wanted.as_ref()).is_ok()
}

/// Keeps what the payment workflow says about one gift. A payment has one
/// amount for ever, and a refund that has arrived is never undone by an older
/// notice.
async fn receive(req: Req) -> Answer {
    let settings = &req.app.config.donations;
    if !is_token(req.header("authorization"), settings.sync_token.as_deref()) {
        return Ok(Reply::status_text(401));
    }
    let Some((campaign, start)) = &settings.campaign else {
        return Ok(Reply::status_text(503));
    };
    let Ok(gift) = RECEIPT.parse(&req.body) else {
        return Ok(Reply::status_text(400));
    };
    let text = |key| gift.get(key).and_then(Js::as_str).unwrap_or_default();
    if text("campaignId") != campaign {
        return Ok(Reply::status_text(403));
    }
    let Some(paid) = gift.get("paidAt").and_then(date_ms) else {
        return Ok(Reply::status_text(400));
    };
    if paid < start.ms() {
        return Ok(Reply::status_text(204));
    }
    if paid > now_ms() + CLOCK_SKEW_MS {
        return Ok(Reply::status_text(400));
    }
    let kept = sqlx::query!(
        r#"INSERT INTO "DonationReceipt" AS r
             ("campaignId", "paymentId", "paidAt", "paidCents", "refundedCents")
           VALUES ($1, $2, $3, $4, $5)
           ON CONFLICT ("campaignId", "paymentId") DO UPDATE
             SET "refundedCents" = GREATEST(r."refundedCents", EXCLUDED."refundedCents")
             WHERE r."paidCents" = EXCLUDED."paidCents" AND r."paidAt" = EXCLUDED."paidAt""#,
        campaign,
        text("paymentId"),
        Date::from_ms(paid).utc(),
        int(gift.get("paidCents")),
        int(gift.get("refundedCents"))
    )
    .execute(&req.app.db)
    .await?;
    Ok(match kept.rows_affected() {
        0 => Reply::status_text(409),
        _ => Reply::status_text(204),
    })
}

/// Public totals. The checkout address is there even when the totals are not.
async fn progress(req: Req) -> Answer<impl Typed> {
    #[derive(Serialize)]
    #[cfg_attr(test, derive(ts_rs::TS), ts(rename = "DonationProgress"))]
    struct Body<'a> {
        checkoutUrl: Option<&'a str>,
        additionalCents: Option<i64>,
    }
    let settings = &req.app.config.donations;
    let mut additional = None;
    if let Some((campaign, start)) = &settings.campaign {
        let sum = sqlx::query_scalar!(
            r#"SELECT COALESCE(SUM("paidCents"), 0) - COALESCE(SUM("refundedCents"), 0) AS "net!"
               FROM "DonationReceipt" WHERE "campaignId" = $1 AND "paidAt" >= $2"#,
            campaign,
            start.utc()
        )
        .fetch_one(&req.app.db)
        .await;
        match sum {
            Ok(net) => additional = Some(net),
            Err(error) => eprintln!("Unable to read donation campaign progress: {error}"),
        }
    }
    Ok(Reply::ok(&Body {
        checkoutUrl: settings.checkout_url.as_deref(),
        additionalCents: additional,
    }))
}
