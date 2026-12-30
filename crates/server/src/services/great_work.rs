//! `backend/src/services/greatWorkMachines.ts`: a learner's saved machines.

use std::sync::LazyLock;

use brightboost_engine::studio::StudioDraft;
use serde::Serialize;

use crate::db::{Date, Json};
use crate::http::reply::Stop;
use crate::js::Js;
use crate::zod::{Schema, array, boolean, number, object, string};

pub const MACHINE_TYPE: &str = "great_work_machine";

static STORED: LazyLock<Schema> = LazyLock::new(|| {
    let count = || number().int().nonnegative();
    let product = object([
        ("canonical", string()),
        ("count", count()),
        ("firstTick", count()),
    ]);
    let last_run = object([
        ("solved", boolean()),
        ("cycles", count()),
        ("cost", count()),
        ("area", count()),
        ("instructions", count()),
        ("produced", array(product)),
        ("mirrored", boolean()),
        ("engineVersion", string()),
        ("verifiedAt", string().datetime(None)),
    ]);
    object([
        ("revision", count().at_least(1.0, None)),
        ("parentCreationId", string().uuid(None).nullable()),
        ("lastRun", last_run),
    ])
    .passthrough()
});

/// `machineDTO`.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Machine {
    pub id: String,
    pub courseId: String,
    pub updatedAt: Date,
    pub revision: Js,
    pub parentCreationId: Js,
    pub content: Js,
    pub lastRun: Js,
}

impl Machine {
    /// Reads a stored row. One that no longer passes the checks a save makes is
    /// an error, as it is in Node.
    pub fn read(id: String, courseId: String, updatedAt: Date, row: &Json) -> Result<Self, Stop> {
        let broken = |what: &str| Stop::Unexpected(format!("machine {id}: {what}"));
        let stored = STORED
            .parse(&row.value())
            .map_err(|issues| broken(crate::zod::first_message(&issues)))?;
        let Js::Obj(mut draft) = stored else {
            return Err(broken("not an object"));
        };
        let mut take = |key| draft.remove(key).unwrap_or(Js::Null);
        let (revision, parentCreationId) = (take("revision"), take("parentCreationId"));
        let lastRun = take("lastRun");
        let content = Js::Obj(draft);
        parse_draft(&content).map_err(broken)?;
        Ok(Self {
            id,
            courseId,
            updatedAt,
            revision,
            parentCreationId,
            content,
            lastRun,
        })
    }
}

/// `parseStudioDraft`, or the code it throws.
pub fn parse_draft(draft: &Js) -> Result<StudioDraft, &'static str> {
    StudioDraft::parse(draft.into()).map_err(|error| error.code())
}
