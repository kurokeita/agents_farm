//! What the reviewers of a run found, and which of it the run fixes.

use serde::{Deserialize, Serialize};

/// The Judge checks a finding against the code from this score on.
pub const CHECK_FROM: u8 = 50;
/// Fix gets a confirmed finding from this score on.
pub const FIX_FROM: u8 = 80;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Finding {
    pub title: String,
    pub file: String,
    pub line: Option<u64>,
    pub body: String,
    /// `None` until the Judge has it.
    #[serde(flatten)]
    pub judgment: Option<Judgment>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Judgment {
    pub score: u8,
    pub verdict: Verdict,
    pub reason: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Confirmed,
    Refuted,
    Unchecked,
}

impl Verdict {
    pub fn name(self) -> &'static str {
        match self {
            Verdict::Confirmed => "confirmed",
            Verdict::Refuted => "refuted",
            Verdict::Unchecked => "unchecked",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct FixResult {
    /// Its place in the Judge's list, from 1.
    pub finding: usize,
    pub fixed: bool,
    pub reason: String,
}

#[derive(Default)]
pub struct Review {
    pub reviewers: usize,
    pub failed: usize,
    pub found: Vec<Finding>,
    pub judged: Vec<Finding>,
    pub fixes: Vec<FixResult>,
}

#[derive(PartialEq, Debug)]
pub struct Parked<'a> {
    pub finding: &'a Finding,
    pub score: u8,
    pub verdict: Verdict,
    pub reason: &'a str,
}

pub fn are_judged(findings: &[Finding]) -> bool {
    findings.iter().all(|finding| {
        let judgment = finding.judgment.as_ref();
        judgment.is_some_and(|j| j.score < CHECK_FROM || j.verdict != Verdict::Unchecked)
    })
}

fn is_to_fix(judgment: &Judgment) -> bool {
    judgment.score >= FIX_FROM && judgment.verdict == Verdict::Confirmed
}

impl Review {
    fn numbered(&self) -> impl Iterator<Item = (usize, &Finding, &Judgment)> {
        let judged = (1..).zip(&self.judged);
        judged.filter_map(|(number, finding)| Some((number, finding, finding.judgment.as_ref()?)))
    }

    /// Each with the number that its `FixResult` names.
    pub fn to_fix(&self) -> Vec<(usize, &Finding)> {
        self.numbered()
            .filter(|(_, _, judgment)| is_to_fix(judgment))
            .map(|(number, finding, _)| (number, finding))
            .collect()
    }

    /// Every finding that the run did not fix.
    pub fn parked(&self) -> Vec<Parked<'_>> {
        let parked = |(number, finding, judgment)| {
            let judgment: &Judgment = judgment;
            let result = self.fixes.iter().find(|fix| fix.finding == number);
            let reason = match result {
                _ if !is_to_fix(judgment) => judgment.reason.as_str(),
                Some(fix) if fix.fixed => return None,
                Some(fix) => &fix.reason,
                None => "The Fix agent reported no result for it.",
            };
            Some(Parked {
                finding,
                score: judgment.score,
                verdict: judgment.verdict,
                reason,
            })
        };
        self.numbered().filter_map(parked).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn judged(score: u8, verdict: Verdict) -> Finding {
        Finding {
            title: format!("{} at {score}", verdict.name()),
            file: "src/main.rs".into(),
            line: None,
            body: String::new(),
            judgment: Some(Judgment {
                score,
                verdict,
                reason: "The Judge's reason.".into(),
            }),
        }
    }

    #[test]
    fn a_finding_has_to_be_checked_from_50_on() {
        use Verdict::*;
        assert!(are_judged(&[]));
        assert!(are_judged(&[judged(49, Unchecked)]));
        assert!(!are_judged(&[judged(49, Unchecked), judged(50, Unchecked)]));
        assert!(are_judged(&[judged(50, Confirmed), judged(100, Refuted)]));
        let raw = Finding {
            judgment: None,
            ..judged(0, Unchecked)
        };
        assert!(!are_judged(&[raw]));
    }

    #[test]
    fn only_a_confirmed_finding_from_80_on_is_fixed_and_the_rest_is_parked() {
        use Verdict::*;
        let result = |finding, fixed| FixResult {
            finding,
            fixed,
            reason: "The Fix agent's reason.".into(),
        };
        let review = Review {
            judged: vec![
                judged(100, Refuted),
                judged(81, Confirmed),
                judged(80, Confirmed),
                judged(80, Confirmed),
                judged(79, Confirmed),
                judged(20, Unchecked),
            ],
            // One is not fixed and one has no result. A result for a parked one changes nothing.
            fixes: vec![result(3, false), result(2, true), result(5, true)],
            ..Review::default()
        };

        let numbers: Vec<_> = review.to_fix().iter().map(|(number, _)| *number).collect();
        assert_eq!(numbers, [2, 3, 4]);
        let parked: Vec<_> = review
            .parked()
            .iter()
            .map(|p| (p.score, p.verdict, p.reason))
            .collect();
        assert_eq!(
            parked,
            [
                (100, Refuted, "The Judge's reason."),
                (80, Confirmed, "The Fix agent's reason."),
                (80, Confirmed, "The Fix agent reported no result for it."),
                (79, Confirmed, "The Judge's reason."),
                (20, Unchecked, "The Judge's reason."),
            ]
        );
    }
}
