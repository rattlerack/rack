//! Which libraries of the toolchain a crate needs. The compiler is asked, and nothing is guessed from the source. [`ask`] follows the
//! Lean model in formal/RackFormal/BuildFile.lean, whose ask it is; tests/model checks them against each other, and a defect is fixed in
//! the model first.

use rack_schema::Libraries;

/// What the compiler says of a crate that is given some libraries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// It compiles.
    Compiles,
    /// These are missing, of those that the toolchain has.
    Asks(Libraries),
    /// It does not compile, for another reason.
    Fails,
}

/// What a crate is given, by who names it, and whether the compiler was content in the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asked {
    /// Those of the crate itself, which its tests have too.
    pub own: Libraries,
    /// Those that only its tests name.
    pub tests: Libraries,
    /// Whether the crate compiled, alone and with its tests, given what the compiler asked for.
    pub compiles: bool,
}

/// Asks for the crate alone and then with its tests. `say(given, with_tests)` runs the compiler. `had` is what the crate's BUILD.bazel gives
/// now, to the crate and to its tests, and `may_drop` whether what is not asked for any more goes. Where the compiler is not content, or
/// nothing may go, what the file gives stays beside what was asked for.
///
/// A crate that does not compile alone is not run with its tests: they are built from the same source, so the compiler would not be content,
/// and what it asked for could be the crate's own.
///
/// # Errors
///
/// That of `say`, at once.
pub fn ask<E>(had: (Libraries, Libraries), may_drop: bool, say: &mut dyn FnMut(Libraries, bool) -> Result<Answer, E>) -> Result<Asked, E> {
    let (own, alone) = climb(Libraries::default(), false, say)?;
    let (all, compiles) = if alone { climb(own, true, say)? } else { (own, false) };
    let tests = all.without(own);
    if compiles && may_drop {
        return Ok(Asked { own, tests, compiles });
    }
    let own = own.and(had.0);
    Ok(Asked { own, tests: tests.and(had.1).without(own), compiles })
}

/// Gives what the compiler asks for until it is content, or asks for nothing that is not given yet: what is given in the end, and whether
/// it is content.
fn climb<E>(mut given: Libraries, with_tests: bool, say: &mut dyn FnMut(Libraries, bool) -> Result<Answer, E>) -> Result<(Libraries, bool), E> {
    loop {
        match say(given, with_tests)? {
            Answer::Compiles => return Ok((given, true)),
            Answer::Asks(missing) if !missing.without(given).is_empty() => given = given.and(missing),
            Answer::Asks(_) | Answer::Fails => return Ok((given, false)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The model's compiler always answers. Here one cannot be run, and its error is what the caller gets, with no further run.
    #[test]
    fn a_compiler_that_cannot_be_run_ends_the_asking() {
        let alloc = Libraries::named("alloc").unwrap();
        for (broken_at, answers) in [(1, vec![]), (2, vec![Answer::Asks(alloc)]), (3, vec![Answer::Asks(alloc), Answer::Compiles])] {
            let mut runs = 0;
            let asked = ask((alloc, alloc), true, &mut |_, _| {
                runs += 1;
                answers.get(runs - 1).copied().ok_or("no compiler")
            });
            assert_eq!((asked, runs), (Err("no compiler"), broken_at));
        }
    }
}
