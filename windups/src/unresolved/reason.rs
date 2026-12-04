//! The one list of unresolved reasons Jack can record and Daniel will accept.
//!
//! Codes, kinds and descriptions live here. `seed` upserts every variant into
//! `unresolved_reasons` when a catalog is opened, so the table is not a second
//! hand-maintained list.

/// A stable code stored on `unresolved.reason` and in Jack's handoff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Reason {
    /// No source knows it (yet).
    NoMatch,
    /// More than one exact match; not possible with the available information.
    Ambiguous,
    /// A source failed (network, quota).
    SourceError,
    /// Sources disagree; needs a judgement.
    Conflict,
    /// Needs reading/judgement beyond exact rules.
    NeedsLlmWindup,
    /// Needs a flag from the user (`--year`, `--imdb`, `--name`).
    NeedsFlags,
    /// Needs a judgement (the same work, or a source-only hit).
    NeedsJudgment,
    /// The picked candidate could not be fetched in full.
    PickFetchFailed,
    /// A year the user gave does not match what sources returned.
    YearMismatch,
    /// Found sources name different works.
    SourcesDisagree,
    /// Fewer confirming sources than `[matching] min_confirming`.
    TooFewSources,
    /// The given id was not found at the source.
    IdNotFound,
    /// A later review pass flagged something for a person to look at.
    ReviewFlag,
}

impl Reason {
    /// Every variant, in a stable order. This is the allowed set for the catalog.
    pub const ALL: &'static [Reason] = &[
        Reason::NoMatch,
        Reason::Ambiguous,
        Reason::SourceError,
        Reason::Conflict,
        Reason::NeedsLlmWindup,
        Reason::NeedsFlags,
        Reason::NeedsJudgment,
        Reason::PickFetchFailed,
        Reason::YearMismatch,
        Reason::SourcesDisagree,
        Reason::TooFewSources,
        Reason::IdNotFound,
        Reason::ReviewFlag,
    ];

    /// The stored code (`year_mismatch`, `no_match`, …).
    pub fn as_str(self) -> &'static str {
        match self {
            Reason::NoMatch => "no_match",
            Reason::Ambiguous => "ambiguous",
            Reason::SourceError => "source_error",
            Reason::Conflict => "conflict",
            Reason::NeedsLlmWindup => "needs_llm_windup",
            Reason::NeedsFlags => "needs_flags",
            Reason::NeedsJudgment => "needs_judgment",
            Reason::PickFetchFailed => "pick_fetch_failed",
            Reason::YearMismatch => "year_mismatch",
            Reason::SourcesDisagree => "sources_disagree",
            Reason::TooFewSources => "too_few_sources",
            Reason::IdNotFound => "id_not_found",
            Reason::ReviewFlag => "review_flag",
        }
    }

    /// `time`: retry later. `resource`: wait for `needs_windup`.
    pub fn kind(self) -> &'static str {
        match self {
            Reason::NoMatch
            | Reason::Ambiguous
            | Reason::SourceError
            | Reason::PickFetchFailed
            | Reason::TooFewSources
            | Reason::IdNotFound => "time",
            Reason::Conflict
            | Reason::NeedsLlmWindup
            | Reason::NeedsFlags
            | Reason::NeedsJudgment
            | Reason::YearMismatch
            | Reason::SourcesDisagree
            | Reason::ReviewFlag => "resource",
        }
    }

    /// Who can settle a resource reason, if any.
    pub fn needs_windup(self) -> Option<&'static str> {
        match self {
            Reason::Conflict
            | Reason::NeedsLlmWindup
            | Reason::NeedsJudgment
            | Reason::SourcesDisagree => Some("sammy"),
            Reason::NeedsFlags | Reason::YearMismatch | Reason::ReviewFlag => Some("user"),
            _ => None,
        }
    }

    /// Short description stored beside the code.
    pub fn description(self) -> &'static str {
        match self {
            Reason::NoMatch => "no source knows it (yet)",
            Reason::Ambiguous => {
                "more than one exact match; not possible with the available information"
            }
            Reason::SourceError => "a source failed (network, quota)",
            Reason::Conflict => "sources disagree; needs a judgement",
            Reason::NeedsLlmWindup => "needs reading/judgement beyond exact rules",
            Reason::NeedsFlags => {
                "needs a flag from the user (--year, --imdb, --name); the information available cannot tell"
            }
            Reason::NeedsJudgment => "needs a judgement (the same work, or a source-only hit)",
            Reason::PickFetchFailed => "the picked candidate could not be fetched in full",
            Reason::YearMismatch => "a year the user gave does not match what sources returned",
            Reason::SourcesDisagree => "found sources name different works",
            Reason::TooFewSources => "fewer confirming sources than [matching] min_confirming",
            Reason::IdNotFound => "the given id was not found at the source",
            Reason::ReviewFlag => "a later review pass flagged something for a person to look at",
        }
    }

    /// The variant for a stored code, if it is one of [`Reason::ALL`].
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|r| r.as_str() == s)
    }
}

impl std::fmt::Display for Reason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Upserts every [`Reason`] into `unresolved_reasons`. Called when a catalog is opened so
/// the table follows this list, not a separately maintained SQL seed.
pub fn seed(c: &rusqlite::Connection) -> rusqlite::Result<()> {
    for r in Reason::ALL {
        c.execute(
            "INSERT INTO unresolved_reasons(reason, kind, needs_windup, description) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(reason) DO UPDATE SET
               kind = excluded.kind,
               needs_windup = excluded.needs_windup,
               description = excluded.description",
            rusqlite::params![r.as_str(), r.kind(), r.needs_windup(), r.description()],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_is_unique_and_parses() {
        let mut seen = std::collections::BTreeSet::new();
        for r in Reason::ALL {
            assert!(seen.insert(r.as_str()), "duplicate code {}", r.as_str());
            assert_eq!(Reason::parse(r.as_str()), Some(*r));
            assert!(matches!(r.kind(), "time" | "resource"));
        }
        assert!(Reason::parse("made_up").is_none());
    }
}
