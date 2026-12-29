//! In which builds rack takes the members of a workspace: a large one has a build of its own, after all that it uses, and the
//! others share one wherever they can. They follow the Lean model in formal/RackFormal/Builds.lean, definition by definition:
//! [`builds`] and [`built`]. tests/model checks the two against each other; a defect is fixed in the model first.

/// One of the members asked for, or one below them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedMember {
    pub name: String,
    /// Its rack.toml says that it is large.
    pub large: bool,
    /// The command is for it: its tests are part of the work.
    pub asked: bool,
    /// Every result of its own proofs is at hand.
    pub proved: bool,
    /// All members that it uses, however far below; with those of its tests where they are part of the work.
    pub uses: Vec<String>,
}

/// One build: the members that it is for. What they use is proved in it too, or taken from those before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Build {
    /// It is for a large member, which shares it with no other.
    pub alone: bool,
    pub members: Vec<String>,
}

/// Whether a build is for this member: each that is asked for, and each large one below them that is still to be proved. Any
/// other below is proved in the first build that uses it.
fn wanted(m: &PlannedMember) -> bool {
    m.asked || (m.large && !m.proved)
}

/// Whether none of these builds is for a member that `m` uses.
fn free(m: &PlannedMember, bs: &[Build]) -> bool {
    bs.iter().all(|b| b.members.iter().all(|n| !m.uses.contains(n)))
}

/// Puts a member that is not large in the first shared build after which none is for a member that it uses, or in a new one at
/// the end.
fn join(m: &PlannedMember, bs: &mut Vec<Build>) {
    match (0..bs.len()).find(|i| !bs[*i].alone && free(m, &bs[i + 1..])) {
        Some(i) => bs[i].members.push(m.name.clone()),
        None => bs.push(Build { alone: false, members: vec![m.name.clone()] }),
    }
}

/// The builds, one after another, for these members, each of which comes after those that it uses.
pub fn builds(ms: &[PlannedMember]) -> Vec<Build> {
    let mut bs = Vec::new();
    for m in ms.iter().filter(|m| wanted(m)) {
        if m.large {
            bs.push(Build { alone: true, members: vec![m.name.clone()] });
        } else {
            join(m, &mut bs);
        }
    }
    bs
}

/// The members that count as built when the first `passed` builds passed and the next one did not, or there is none: a build that
/// fails counts for none of its members, and ends the command.
pub fn built(bs: &[Build], passed: usize) -> Vec<String> {
    bs.iter().take(passed).flat_map(|b| b.members.iter().cloned()).collect()
}
