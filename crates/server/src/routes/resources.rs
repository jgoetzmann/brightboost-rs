//! `backend/src/routes/resources.ts`: worksheets and guides, in English or
//! Spanish. `data/print.html` is the page a teacher prints.

use std::sync::LazyLock;

use serde::Serialize;

use crate::auth::Role;
use crate::db::Date;
use crate::http::encode::Shared;
use crate::http::reply::{Answer, HTML, OrFail, Reply, Stop, refuse};
use crate::http::route::{Req, Route, get};
use crate::js::{self, Js};

/// A resource reads the same to every teacher.
static ANSWERS: LazyLock<Shared> = LazyLock::new(Shared::default);

const PRINT_PAGE: &str = include_str!("../../data/print.html");

pub fn routes() -> Vec<Route> {
    vec![
        get("/api/teacher/resources", list)
            .role(Role::Teacher)
            .reads(),
        get("/api/teacher/resources/:id", one)
            .role(Role::Teacher)
            .reads(),
        get("/api/teacher/resources/:id/print", print)
            .role(Role::Teacher)
            .reads(),
    ]
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "TeacherResource"))]
struct Resource {
    id: String,
    title: String,
    description: String,
    r#type: String,
    moduleSlug: Option<String>,
    category: String,
    contentHtml: Option<String>,
    contentUrl: Option<String>,
    printable: bool,
    titleEs: Option<String>,
    descriptionEs: Option<String>,
    contentHtmlEs: Option<String>,
    createdAt: Date,
    updatedAt: Date,
}

impl Resource {
    /// The Spanish text where there is some.
    fn localized(mut self, spanish: bool) -> Self {
        let translated = |text: &Option<String>| text.clone().filter(|t| !t.is_empty());
        if spanish {
            self.title = translated(&self.titleEs).unwrap_or(self.title);
            self.description = translated(&self.descriptionEs).unwrap_or(self.description);
            self.contentHtml = translated(&self.contentHtmlEs).or(self.contentHtml);
        }
        self
    }
}

/// `es`, `es-MX` and `es_419` are Spanish; everything else is English.
fn wants_spanish(req: &Req) -> bool {
    let lang = js::trim(req.query_str("lang").unwrap_or_default()).to_lowercase();
    lang == "es" || lang.starts_with("es-") || lang.starts_with("es_")
}

/// A filter's value: nothing for an absent one or `all`.
fn filter(req: &Req, name: &str, error: &str) -> Result<Option<String>, Stop> {
    let value = req.query.get(name).filter(|value| value.truthy());
    let Some(value) = value.filter(|value| value.as_str() != Some("all")) else {
        return Ok(None);
    };
    match js::to_string(value) {
        Some(text) => Ok(Some(text)),
        None => refuse(500, error),
    }
}

async fn list(req: Req) -> Answer<Vec<Resource>> {
    const FAILED: &str = "Failed to fetch resources";
    let general = req.query.get("moduleSlug").and_then(Js::as_str) == Some("general");
    let module = filter(&req, "moduleSlug", FAILED)?.filter(|_| !general);
    let user = req.user()?;
    let resources = sqlx::query_as!(
        Resource,
        r#"SELECT id, title, description, type AS "type!", "moduleSlug", category, "contentHtml",
                  "contentUrl", printable, "titleEs", "descriptionEs", "contentHtmlEs",
                  "createdAt" AS "createdAt: Date", "updatedAt" AS "updatedAt: Date"
           FROM "Resource"
           WHERE ($1::text IS NULL OR "moduleSlug" = $1) AND (NOT $2 OR "moduleSlug" IS NULL)
             AND ($3::text IS NULL OR type = $3) AND ($4::text IS NULL OR category = $4)
             AND ($8 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $5 AND role = $6 AND "sessionVersion" = $7))
           ORDER BY "moduleSlug" ASC, category ASC, title ASC"#,
        module,
        general,
        filter(&req, "type", FAILED)?,
        filter(&req, "category", FAILED)?,
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_all(&req.app.db);
    let resources = req.proven(resources).await.or_fail(FAILED)?;
    let spanish = wants_spanish(&req);
    let resources = resources.into_iter().map(|r| r.localized(spanish));
    Ok(Reply::ok(&resources.collect::<Vec<_>>()))
}

async fn found(req: &Req, error: &str) -> Result<Resource, Stop> {
    let user = req.user()?;
    let resource = sqlx::query_as!(
        Resource,
        r#"SELECT id, title, description, type AS "type!", "moduleSlug", category, "contentHtml",
                  "contentUrl", printable, "titleEs", "descriptionEs", "contentHtmlEs",
                  "createdAt" AS "createdAt: Date", "updatedAt" AS "updatedAt: Date"
           FROM "Resource" WHERE id = $1 AND ($5 OR EXISTS (
             SELECT 1 FROM "User" WHERE id = $2 AND role = $3 AND "sessionVersion" = $4))"#,
        req.params.get("id"),
        user.id,
        user.role.as_str(),
        user.version,
        req.session.is_settled()
    )
    .fetch_optional(&req.app.db);
    match req.proven(resource).await.or_fail(error)? {
        Some(resource) => Ok(resource.localized(wants_spanish(req))),
        None => refuse(404, "Resource not found"),
    }
}

async fn one(req: Req) -> Answer<Resource> {
    let resource = found(&req, "Failed to fetch resource").await?;
    Ok(Reply::stored(&ANSWERS.json(&resource)))
}

/// The worksheets are written by the team, so their HTML goes in as it is.
async fn print(req: Req) -> Answer {
    let resource = found(&req, "Failed to generate printable version").await?;
    let Some(content) = resource.contentHtml.filter(|html| !html.is_empty()) else {
        return refuse(400, "Resource has no printable content");
    };
    let (lang, name, date) = if wants_spanish(&req) {
        ("es", "Nombre", "Fecha")
    } else {
        ("en", "Name", "Date")
    };
    let subtitle = match resource.description.as_str() {
        "" => String::new(),
        text => format!("\n    <div class=\"subtitle\">{text}</div>"),
    };
    let name_date = if resource.r#type == "WORKSHEET" {
        format!(
            "\n  <div class=\"name-date\">\n    <div>{name}: <span>&nbsp;</span></div>\n    \
             <div>{date}: <span>&nbsp;</span></div>\n  </div>"
        )
    } else {
        String::new()
    };
    let page = fill(PRINT_PAGE, |marker| match marker {
        "lang" => lang,
        "title" => &resource.title,
        "subtitle" => &subtitle,
        "nameDate" => &name_date,
        _ => &content,
    });
    Ok(Reply::stored(&ANSWERS.keep(HTML, page.into_bytes())))
}

/// Puts a value in place of each `{{marker}}`; values are not read again.
fn fill<'a>(page: &'a str, value: impl Fn(&str) -> &'a str) -> String {
    let mut parts = page.split("{{");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let (marker, rest) = part.split_once("}}").unwrap_or((part, ""));
        out.push_str(value(marker));
        out.push_str(rest);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::fill;

    #[test]
    fn a_filled_value_is_not_filled_again() {
        let value = |marker: &str| match marker {
            "a" => "{{b}}",
            _ => "2",
        };
        assert_eq!(fill("x{{a}}y{{b}}z", value), "x{{b}}y2z");
    }
}
