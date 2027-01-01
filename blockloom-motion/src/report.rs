//! What a match comes to: the kept trials held against what was found, and in
//! plain words how far that can be leaned on.

use crate::example::{Motion, Role};
use crate::hold::{Against, Case, Heard};
use crate::search::{Candidate, Found, Known, Origin};
use crate::{Quantity, Recipe, Stage};
use serde::{Deserialize, Serialize};

/// How a recipe stands, from best to worst.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Standing {
    /// It matches a trial it was not worked out from.
    Checked,
    /// It does, but somebody had seen that trial before they changed
    /// something.
    CheckedAgain,
    /// It matches what it was worked out from and nothing else was tried.
    #[default]
    Unchecked,
    /// The trials leave something open that it needs.
    NotShown,
    /// Quite different settings match as well.
    Several,
    /// It doesn't match a trial that was kept from it.
    FailsCheck,
    /// Nothing in reach matches what it was worked out from.
    NoMatch,
}

impl Standing {
    /// Good enough to put in without a second word.
    pub fn settled(self) -> bool {
        matches!(self, Self::Checked | Self::CheckedAgain)
    }

    pub fn says(self) -> &'static str {
        match self {
            Self::Checked => "Matches, and holds in a trial it never saw",
            Self::CheckedAgain => {
                "Matches, and holds in the check trial, which was looked at before this match"
            }
            Self::Unchecked => "Matches what it learned from, and was never checked",
            Self::NotShown => "These trials leave part of it open",
            Self::Several => "Quite different settings match just as well",
            Self::FailsCheck => "Matches what it learned from, and fails the check trial",
            Self::NoMatch => "Nothing in reach moves like the example",
        }
    }

    /// What would make it better.
    pub fn next(self) -> &'static str {
        match self {
            Self::Checked => "",
            Self::CheckedAgain => "A new trial kept to check with would say more",
            Self::Unchecked => "Add a trial, set it to Check and match again",
            Self::NotShown => "Record a trial that shows it, or switch off what isn't shown",
            Self::Several => "Add a trial that tells them apart, or choose one of them yourself",
            Self::FailsCheck => {
                "Look at where it goes wrong: something the settings don't cover may be at work"
            }
            Self::NoMatch => {
                "See that the trials are of this prop, and look for what the settings don't cover, like something in its way"
            }
        }
    }
}

/// The whole of a match, kept beside the example so that it can be read again.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Match {
    /// Of everything it was worked out from. When that is no longer so, this
    /// is an old one.
    pub key: String,
    pub found: Found,
    pub standing: Standing,
    /// Steps a second it holds for.
    pub rate: f64,
    /// Learning and kept trials it used, and trials it couldn't use and why.
    pub learn: usize,
    pub check: usize,
    pub unused: Vec<(String, String)>,
    /// What to know that stops nothing.
    pub notes: Vec<String>,
    /// A trial that would tell the candidates apart.
    pub ask: Option<crate::suggest::Ask>,
    /// What those candidates do when something new happens to them.
    pub probe: Option<crate::suggest::Probe>,
    /// Seconds it took.
    pub took: f64,
}

impl Match {
    pub fn candidate(&self, id: &str) -> Option<&Candidate> {
        self.found.candidates.iter().find(|c| c.id == id)
    }

    /// How one of its candidates stands. Only the one put forward can be
    /// settled: any other is somebody's own choice.
    pub fn stands(&self, id: &str) -> Standing {
        let picked = self.found.picked().is_some_and(|c| c.id == id);
        let Some(one) = self.candidate(id) else {
            return Standing::NoMatch;
        };
        if picked {
            return self.standing;
        }
        if !one.bears() {
            Standing::NoMatch
        } else if one.check.iter().any(|c| !c.bears()) {
            Standing::FailsCheck
        } else if self.standing == Standing::Several || one.from == Origin::Other {
            Standing::Several
        } else {
            Standing::Unchecked
        }
    }
}

/// Plays what was found through the trials that were kept, all of it at once
/// and only now, and says how it stands.
pub fn weigh(
    motion: &Motion,
    key: &str,
    learn: &[Case],
    mut found: Found,
    kept: &[Case],
    stage: Option<&mut dyn Stage>,
) -> Result<Match, String> {
    if let Some(stage) = stage
        && !kept.is_empty()
    {
        let recipes: Vec<Recipe> = found.candidates.iter().map(|c| c.recipe.clone()).collect();
        let runs = stage.play(&recipes)?;
        for (one, runs) in found.candidates.iter_mut().zip(runs) {
            one.check = kept.iter().zip(&runs).map(|(c, r)| c.hold(r)).collect();
        }
    }
    let mut out = Match {
        key: key.into(),
        rate: learn.first().map_or(0.0, |c| c.rate),
        learn: learn.len(),
        check: kept.len(),
        ..Match::default()
    };
    for case in learn.iter().chain(kept) {
        let all = case.notes.iter().map(|n| format!("{}: {n}", case.name));
        out.notes.extend(all);
    }
    notes(motion, &found, &mut out.notes);
    out.standing = stand(motion, key, &found, kept);
    out.found = found;
    Ok(out)
}

fn notes(motion: &Motion, found: &Found, out: &mut Vec<String>) {
    let by = |from| found.candidates.iter().find(|c| c.from == from);
    if by(Origin::Now).is_some_and(Candidate::bears) {
        out.push("As it is now it matches already, so nothing has to change".into());
    }
    if found.candidates.iter().all(|c| c.from != Origin::Fitted) {
        out.push(
            "What was read off the trials was near enough, so nothing was searched for".into(),
        );
    }
    for (q, known) in &found.known {
        match known {
            Known::Nothing => out.push(format!(
                "{} makes no difference in these trials, so it stays as it is",
                q.name()
            )),
            Known::Unasked if found.picked().is_some_and(Candidate::bears) => out.push(format!(
                "How far off {} could be wasn't worked out: it had its {} goes",
                q.name(),
                found.plays
            )),
            _ => {}
        }
    }
    for q in &found.at_end {
        let range = motion.range(*q);
        out.push(format!(
            "{} came out at the end of where it was looked for, {} to {}: widen that if it may go on",
            q.name(),
            range.lo,
            range.hi
        ));
    }
    if !found.picked().is_some_and(Candidate::bears) {
        let all = motion.follows.quantities().iter().map(|(q, _)| *q);
        let off: Vec<&str> = all
            .filter(|q| !motion.range(*q).on)
            .map(Quantity::name)
            .collect();
        if let Some((last, rest)) = off.split_last() {
            let names = match rest.is_empty() {
                true => (*last).to_string(),
                false => format!("{} and {last}", rest.join(", ")),
            };
            out.push(format!(
                "{names} stayed as they are, as nobody asked to look for them: switch on what may be different"
            ));
        }
    }
    let heavy = motion.range(Quantity::Mass).on;
    let loaded = motion.trials.iter().any(|t| !t.off && t.load.is_some());
    if heavy && !loaded {
        out.push(
            "How heavy it is can't be seen without something of known weight on it in one trial"
                .into(),
        );
    }
}

fn stand(motion: &Motion, key: &str, found: &Found, kept: &[Case]) -> Standing {
    let Some(pick) = found.picked() else {
        return Standing::NoMatch;
    };
    if !pick.bears() {
        return Standing::NoMatch;
    }
    if pick.check.iter().any(|c| !c.bears()) {
        return Standing::FailsCheck;
    }
    let open = found
        .known
        .values()
        .any(|k| matches!(k, Known::Loose { .. }));
    if open || found.candidates.iter().any(|c| c.from == Origin::Other) {
        return Standing::Several;
    }
    // It has to have been seen to land, and something has to have mattered.
    let deaf = |held: &[Against]| {
        let unknown = held
            .iter()
            .all(|h| matches!(h.landings, Heard::Unknown { .. }));
        !held.is_empty() && unknown
    };
    let nothing = found.known.values().all(|k| *k == Known::Nothing);
    let sought = motion.sought();
    let unseen = |q: Quantity| found.known.get(&q) == Some(&Known::Nothing);
    let bounce = sought.contains(&Quantity::Bounce) && unseen(Quantity::Bounce);
    if nothing || bounce || found.spent || deaf(&pick.learn) || deaf(&pick.check) {
        return Standing::NotShown;
    }
    if kept.is_empty() {
        return Standing::Unchecked;
    }
    let seen = |id: &str| {
        let trial = motion.trial(id).filter(|t| t.role == Role::Check);
        trial.is_none_or(|t| t.looked.iter().any(|k| k != key))
    };
    if kept.iter().any(|c| seen(&c.trial)) {
        Standing::CheckedAgain
    } else {
        Standing::Checked
    }
}

/// A value with its unit, short.
pub fn said(q: Quantity, v: f64) -> String {
    let unit = q.unit();
    let v = crate::round(v);
    if unit.is_empty() {
        format!("{v}")
    } else {
        format!("{v} {unit}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::example::{Follows, Prop, Range, Trial};
    use crate::search::{Job, find};
    use crate::toy::{self, Toy};

    struct Set {
        motion: Motion,
        job: Job,
        kept: Vec<Case>,
        check: Toy,
    }

    /// What was learned from, and one that was kept, of the same prop or not.
    fn set(job: Job, truth: &[(Quantity, f64)], check: &Job) -> Set {
        let mut motion = Motion::new("a", "A", Prop::default(), job.follows);
        for (q, r) in &job.sought {
            let range = Range {
                on: true,
                lo: r.lo,
                hi: r.hi,
            };
            motion.ranges.insert(*q, range);
        }
        let trial = |id: &str, role| Trial {
            id: id.into(),
            role,
            ..Trial::default()
        };
        motion.trials = job
            .learn
            .iter()
            .map(|c| trial(&c.trial, Role::Learn))
            .collect();
        motion.trials.push(trial("kept", Role::Check));
        let mut kept = toy::cases(&Toy::of(check, truth));
        kept[0].trial = "kept".into();
        kept[0].role = Role::Check;
        let mut check = Toy::of(check, &[]);
        check.now = job.now.clone();
        Set {
            motion,
            job,
            kept,
            check,
        }
    }

    fn run(set: &mut Set) -> Match {
        let mut toy = Toy::of(&set.job, &[]);
        let found = find(&set.job, &mut toy, &mut |_| true).unwrap();
        let (kept, learn) = (&set.kept, &set.job.learn);
        weigh(&set.motion, "k", learn, found, kept, Some(&mut set.check)).unwrap()
    }

    const BALL: [(Quantity, f64); 2] = [(Quantity::Bounce, 0.72), (Quantity::Drag, 0.25)];

    #[test]
    fn a_kept_trial_is_what_settles_it() {
        let job = toy::bounce(&BALL, &[2.0, 1.2], 3.0);
        let higher = toy::bounce(&BALL, &[2.8], 3.0);
        let mut all = set(job, &BALL, &higher);
        let held = run(&mut all);
        assert_eq!(held.standing, Standing::Checked, "{held:#?}");
        // The prop as it is doesn't pass, and a hand's own choice isn't
        // settled by this.
        assert_eq!(held.stands("now"), Standing::NoMatch);

        all.motion.trials[2].looked = vec!["k".into()];
        assert_eq!(run(&mut all).standing, Standing::Checked);
        all.motion.trials[2].looked.push("before".into());
        assert_eq!(run(&mut all).standing, Standing::CheckedAgain);

        // Another ball in the kept trial.
        let dull = [(Quantity::Bounce, 0.5), (Quantity::Drag, 0.25)];
        all.kept = set(all.job.clone(), &dull, &higher).kept;
        assert_eq!(run(&mut all).standing, Standing::FailsCheck);

        // No kept trial at all.
        all.kept.clear();
        assert_eq!(run(&mut all).standing, Standing::Unchecked);
    }

    #[test]
    fn what_the_trials_leave_open_is_never_settled() {
        let truth = [
            (Quantity::Mass, 2.0),
            (Quantity::Stiffness, 6.0),
            (Quantity::Damping, 0.25),
        ];
        let job = toy::swing(&truth, &[(25.0, 0.0)], 4.0);
        let mut all = set(job, &truth, &toy::swing(&truth, &[(12.0, 0.0)], 4.0));
        let held = run(&mut all);
        assert_eq!(held.standing, Standing::Several, "{held:#?}");
        // All of them pass the kept trial, and that settles nothing.
        let others = held
            .found
            .candidates
            .iter()
            .filter(|c| c.from == Origin::Other);
        assert!(others.clone().count() > 0);
        assert!(
            others
                .clone()
                .all(|c| held.stands(&c.id) == Standing::Several)
        );
        assert!(held.notes.iter().any(|n| n.contains("known weight")));
    }

    #[test]
    fn landings_nobody_heard_leave_it_open() {
        let job = toy::bounce(&BALL, &[2.0, 1.2], 3.0);
        let mut all = set(job, &BALL, &toy::bounce(&BALL, &[2.8], 3.0));
        all.job.learn.iter_mut().for_each(|c| c.landed = None);
        assert_eq!(run(&mut all).standing, Standing::NotShown);
        assert!(all.motion.follows == Follows::Height);
    }
}
