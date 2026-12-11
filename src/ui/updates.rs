//! Update-checking and installation state for Settings -> About.

use std::sync::Arc;

use crate::update::{self, Outcome, Release, Version, install};

#[allow(dead_code)]
pub const WEBSITE: &str = "https://github.com/HiveTalk/hushroom";
pub const GITHUB: &str = "https://github.com/HiveTalk/hushroom";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    Current,
    Available,
    Skipped,
    Source,
    Failed,
}

#[derive(Default)]
pub struct UpdateState {
    pub found: Option<Result<Vec<Release>, String>>,
    pub checking: bool,
    pub progress: Option<Arc<install::Progress>>,
    pub install_error: Option<String>,
    pub prepared: Option<install::Prepared>,
}

impl UpdateState {
    pub fn evaluate(&self, nightlies: bool, skipped: Option<&str>) -> (UpdateStatus, Option<Release>) {
        if self.checking {
            return (UpdateStatus::Checking, None);
        }
        let Some(ref found) = self.found else {
            return (UpdateStatus::Idle, None);
        };
        let Ok(releases) = found else {
            return (UpdateStatus::Failed, None);
        };
        let build = crate::build_info::current();
        let Some(current) = Version::parse(build.version()) else {
            return (UpdateStatus::Current, None);
        };
        match update::decide(releases, &current, build.channel(), nightlies, skipped) {
            Outcome::UpToDate => (UpdateStatus::Current, None),
            Outcome::FromSource => (UpdateStatus::Source, None),
            Outcome::Available(r) => (UpdateStatus::Available, Some(r)),
            Outcome::Skipped(r) => (UpdateStatus::Skipped, Some(r)),
        }
    }
}
