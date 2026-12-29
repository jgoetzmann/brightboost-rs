//! Siltglass Dock's authored readings, 0 to 6 cloudiness, lower is clearer (`reedlight.ts`).
use super::Band;
use alloc::vec::Vec;

crate::string_enum! {
    pub enum Condition { Normal = "normal", Storm = "storm", Mixed = "mixed" }
}
crate::string_enum! {
    pub enum Finding { Mesh = "mesh", Reed = "reed", Close = "close" }
}
crate::string_enum! {
    pub enum ControlAnswer { Fixed = "fixed", Module = "module", Value = "value" }
}
crate::string_enum! {
    /// A final claim: a finding, or the wrong idea that filtered water is safe to drink.
    pub enum Claim { Mesh = "mesh", Reed = "reed", Close = "close", Drink = "drink" }
}
crate::string_enum! {
    /// What `checkReport` answers.
    pub enum ReportVerdict {
        Ok = "ok",
        WrongDrink = "wrongDrink",
        WrongCtrl = "wrongCtrl",
        NeedSamples = "needSamples",
        WrongData = "wrongData",
        WrongControl = "wrongControl",
    }
}

/// A screen reading and a reed reading.
pub type Pair = [f64; 2];

/// Means closer than this count as no difference.
const CLOSE: f64 = 0.75;

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub inlet: u8,
    pub flow: u8,
    pub k2: [Pair; 5],
    pub g3_5: [Pair; 5],
}

const NORMAL: Sample = Sample {
    inlet: 6,
    flow: 2,
    k2: [[5.0, 2.0], [4.0, 2.0], [5.0, 3.0], [4.0, 2.0], [5.0, 3.0]],
    g3_5: [[5.0, 3.0], [4.0, 2.0], [5.0, 3.0], [4.0, 3.0], [5.0, 2.0]],
};
const STORM: Sample = Sample {
    inlet: 6,
    flow: 4,
    k2: [[6.0, 4.0], [5.0, 4.0], [6.0, 5.0], [6.0, 4.0], [5.0, 4.0]],
    g3_5: [[6.0, 5.0], [5.0, 4.0], [6.0, 5.0], [6.0, 4.0], [5.0, 4.0]],
};
const MIXED: Sample = Sample {
    inlet: 5,
    flow: 2,
    k2: [[4.0, 4.0], [3.0, 3.0], [4.0, 3.0], [4.0, 2.0], [5.0, 3.0]],
    g3_5: [[4.0, 4.0], [3.0, 3.0], [4.0, 3.0], [4.0, 2.0], [5.0, 3.0]],
};

#[must_use]
pub const fn sample(condition: Condition) -> &'static Sample {
    match condition {
        Condition::Normal => &NORMAL,
        Condition::Storm => &STORM,
        Condition::Mixed => &MIXED,
    }
}

#[derive(Clone, Debug)]
pub struct FieldReport {
    pub condition_id: Condition,
    /// Kept with the report and never judged: a prediction may be wrong.
    pub prediction: Finding,
    pub inflow_matched: bool,
    pub interval_matched: bool,
    pub trials: Vec<Pair>,
    pub control_answer: Option<ControlAnswer>,
    pub claim_answer: Claim,
}

#[must_use]
pub const fn minimum_pairs(band: Band) -> usize {
    match band {
        Band::K2 => 1,
        Band::G35 => 3,
    }
}

/// The mean of each column. No rows give `NaN`, as in JavaScript.
#[must_use]
pub fn means(rows: &[Pair]) -> Pair {
    let sum = rows
        .iter()
        .fold([0.0, 0.0], |[a, b], [c, d]| [a + c, b + d]);
    let count = rows.len() as f64;
    [sum[0] / count, sum[1] / count]
}

#[must_use]
pub fn finding(rows: &[Pair]) -> Finding {
    let [screen, reed] = means(rows);
    if (screen - reed).abs() < CLOSE {
        Finding::Close
    } else if screen < reed {
        Finding::Mesh
    } else {
        Finding::Reed
    }
}

/// Only a fair comparison and a claim that follows from its own readings count.
#[must_use]
pub fn check_report(report: &FieldReport, band: Band) -> ReportVerdict {
    if report.claim_answer == Claim::Drink {
        return ReportVerdict::WrongDrink;
    }
    if !report.inflow_matched || !report.interval_matched {
        return ReportVerdict::WrongCtrl;
    }
    let sample = sample(report.condition_id);
    let reference = match band {
        Band::K2 => &sample.k2,
        Band::G35 => &sample.g3_5,
    };
    if !(minimum_pairs(band)..=reference.len()).contains(&report.trials.len()) {
        return ReportVerdict::NeedSamples;
    }
    if report.trials.iter().zip(reference).any(|(a, b)| a != b) {
        return ReportVerdict::WrongData;
    }
    if band == Band::G35 && report.control_answer != Some(ControlAnswer::Fixed) {
        return ReportVerdict::WrongControl;
    }
    if finding(&report.trials).name() == report.claim_answer.name() {
        ReportVerdict::Ok
    } else {
        ReportVerdict::WrongData
    }
}
