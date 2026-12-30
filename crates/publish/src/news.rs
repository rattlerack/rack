//! Which new version of a can that the registry packages by a recipe is to be brought to the index
//! (specification section 8.5). [`next`] follows formal/RackFormal/Recipe.lean, definition by
//! definition; a defect is fixed there first.

use rack_failure::{Code, Error, Result};
use rack_schema::{EntryVersion, Manifest, Seen, SeenCan, Version, check_can_version_string, compare_versions};

use crate::index::{Index, Indexed};
use crate::recipe::{Recipe, read_recipe};

// --- The model's decision -----------------------------------------------------------------

/// A version of the can in the index, a withdrawn one too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub version: String,
    /// The author's commit that it is made from.
    pub commit: String,
    /// A recipe packages it, and not its author.
    pub recipe: bool,
}

/// A tag of the author's repository that is a version, with or without a v before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    pub version: String,
    /// The commit that it points to, through the tag's own object if it has one.
    pub commit: String,
    /// Its release on GitHub is marked as a pre-release, which says nothing more of a version that is one.
    pub pre: bool,
}

/// What is known of a can.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Can {
    pub listed: Vec<Listed>,
    pub tags: Vec<Tag>,
    /// The versions of it that an open pull request on the index brings, whoever opened it, or that one
    /// of RattleRack's own brought and was closed unmerged.
    pub pulls: Vec<String>,
    /// Its entry says that new versions are not to be brought.
    pub stopped: bool,
}

/// Which version is to be brought, or why none is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    Bring {
        version: String,
        commit: String,
    },
    /// No tag is newer than what is listed.
    Current,
    /// The newest tag's version has a pull request.
    Asked {
        version: String,
    },
    /// The newest tag's version has two tags, at different commits.
    Unclear {
        version: String,
    },
    Stopped,
    Unlisted,
    /// The newest listed version has no recipe: its author packages it.
    ByAuthor,
    /// The newest listed version has no tag of its number.
    Untagged {
        version: String,
    },
    /// The newest listed version has a tag of its number, at another commit than its own.
    Moved {
        version: String,
    },
}

fn le(a: &str, b: &str) -> bool {
    compare_versions(a, b).is_le()
}

fn same(a: &str, b: &str) -> bool {
    compare_versions(a, b).is_eq()
}

fn is_release(version: &str) -> bool {
    Version::of(version).is_release()
}

/// The model's isNew: whether a tag's version is one to bring where `l` is the newest that is listed.
fn is_new(l: &Listed, t: &Tag) -> bool {
    !le(&t.version, &l.version) && if is_release(&t.version) { !t.pre } else { !is_release(&l.version) }
}

/// The model's first: the greatest release of some tags, or their greatest pre-release where there is none.
fn first<'a>(news: &[&'a Tag]) -> Option<&'a Tag> {
    let releases: Vec<&Tag> = news.iter().copied().filter(|t| is_release(&t.version)).collect();
    greatest(&releases, |t| &t.version).or_else(|| greatest(news, |t| &t.version)).copied()
}

/// The last of those with the greatest number, counted from the end.
fn greatest<T>(items: &[T], version: impl Fn(&T) -> &str) -> Option<&T> {
    items.iter().rev().reduce(|best, x| if le(version(best), version(x)) { x } else { best })
}

/// The listed version with the greatest number.
fn newest(listed: &[Listed]) -> Option<&Listed> {
    greatest(listed, |l| &l.version)
}

/// Which new version of a can is to be brought.
pub fn next(c: &Can) -> Next {
    if c.stopped {
        return Next::Stopped;
    }
    let Some(l) = newest(&c.listed) else {
        return Next::Unlisted;
    };
    let own: Vec<&Tag> = c.tags.iter().filter(|t| same(&t.version, &l.version)).collect();
    let news: Vec<&Tag> = c.tags.iter().filter(|t| is_new(l, t)).collect();
    if !l.recipe {
        return Next::ByAuthor;
    }
    if own.is_empty() {
        return Next::Untagged { version: l.version.clone() };
    }
    if !own.iter().any(|t| t.commit == l.commit) {
        return Next::Moved { version: l.version.clone() };
    }
    let Some(t) = first(&news) else {
        return Next::Current;
    };
    let version = t.version.clone();
    if c.pulls.iter().any(|p| same(p, &version)) {
        Next::Asked { version }
    } else if news.iter().all(|u| !same(&u.version, &t.version) || u.commit == t.commit) {
        Next::Bring { version, commit: t.commit.clone() }
    } else {
        Next::Unclear { version }
    }
}

// --- The index and what was seen ----------------------------------------------------------

/// A can whose newest version a recipe packages, and that version.
#[derive(Debug, Clone, Copy)]
pub struct Followed<'a> {
    pub name: &'a str,
    pub newest: &'a EntryVersion,
    /// The recipe of that version, and its file.
    recipe: (&'a Recipe, &'a str),
    indexed: &'a Indexed,
}

/// The answer about a can.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct News {
    pub next: Next,
    /// The answer in words.
    pub why: String,
    /// The version to bring, when there is one.
    pub brought: Option<Brought>,
}

/// A version to bring to the index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Brought {
    pub version: String,
    pub commit: String,
    /// The tag it was found by.
    pub tag: String,
    /// Its recipe: the newest listed version's, with this version in it, and the build script as it was.
    pub recipe: Recipe,
}

fn listed(i: &Indexed) -> Vec<Listed> {
    i.entry.versions.iter().map(|v| Listed { version: v.version.clone(), commit: v.commit.clone(), recipe: v.recipe.is_some() }).collect()
}

/// The version that a tag's name gives, with or without a v before it.
fn version_of(tag: &str) -> Option<&str> {
    let version = tag.strip_prefix('v').unwrap_or(tag);
    check_can_version_string(version).is_ok().then_some(version)
}

/// The cans whose newest version a recipe packages.
pub fn followed(index: &Index) -> Result<Vec<Followed<'_>>> {
    let mut out = Vec::new();
    for (name, indexed) in &index.entries {
        let all = listed(indexed);
        let Some(l) = newest(&all).filter(|l| l.recipe) else {
            continue;
        };
        let (_, newest) = index.version(name, &l.version)?;
        let recipe = index.recipe(name, newest)?.expect("a version with a recipe");
        out.push(Followed { name, newest, recipe: (recipe.0, &newest.version), indexed });
    }
    Ok(out)
}

impl Followed<'_> {
    /// Its entry says that new versions are not to be brought.
    pub fn stopped(&self) -> bool {
        !self.indexed.entry.bot
    }

    /// Which new version is to be brought, by what was seen on GitHub.
    pub fn news(&self, seen: &SeenCan) -> Result<News> {
        let tags: Vec<(&str, Tag)> = seen
            .tags
            .iter()
            .filter_map(|t| {
                let version = version_of(&t.name)?.to_string();
                Some((t.name.as_str(), Tag { version, commit: t.commit.clone(), pre: seen.pre_releases.contains(&t.name) }))
            })
            .collect();
        let can = Can { listed: listed(self.indexed), tags: tags.iter().map(|(_, t)| t.clone()).collect(), pulls: seen.pulls.clone(), stopped: self.stopped() };
        let next = next(&can);
        // The tags of a version and their commits, in words.
        let at = |version: &str, stable: bool| {
            tags.iter().filter(|(_, t)| same(&t.version, version) && !(stable && t.pre && is_release(version))).map(|(name, t)| format!("the tag {name} is at commit {}", t.commit)).collect::<Vec<_>>().join(", and ")
        };
        let (name, l) = (self.name, self.newest);
        let why = match &next {
            Next::Bring { version, commit } => {
                format!("{name}@{version} is new, at commit {commit}")
            }
            Next::Current => format!("no tag is newer than {name}@{}", l.version),
            Next::Asked { version } => format!("{name}@{version} is new, and a pull request brings it, or brought it and was closed"),
            Next::Unclear { version } => format!("it is not clear what {name}@{version} is: {}", at(version, true)),
            Next::Stopped => format!("the entry of {name} says bot = false"),
            Next::Untagged { version } => format!("the listed version {name}@{version} is not at a tag of its number: {} has no tag {version} or v{version}", l.repository),
            Next::Moved { version } => format!(
                "the listed version {name}@{version} is not at a tag of its number: it is listed at commit {}, and {}. The tag was moved since, or it is another library's",
                l.commit,
                at(version, false)
            ),
            Next::Unlisted | Next::ByAuthor => {
                unreachable!("{name} has a version that a recipe packages")
            }
        };
        let brought = match &next {
            Next::Bring { version, commit } => {
                let (tag, _) = tags.iter().find(|(_, t)| &t.version == version && &t.commit == commit && !(t.pre && is_release(version))).expect("the tag of the version");
                Some(Brought { version: version.clone(), commit: commit.clone(), tag: tag.to_string(), recipe: self.recipe_for(version)? })
            }
            _ => None,
        };
        Ok(News { next, why, brought })
    }

    fn recipe_for(&self, version: &str) -> Result<Recipe> {
        let (Recipe { manifest: data, script }, of) = self.recipe;
        let m = read_recipe(data, &format!("{}@{of}", self.name))?;
        Ok(Recipe { manifest: rack_project::edit_manifest(data, &Manifest { version: version.to_string(), ..m })?, script: script.clone() })
    }
}

/// What was seen of each can followed, but for a stopped one, of which nothing need be; and of no other.
pub fn match_seen<'a>(cans: &[Followed], seen: &'a Seen) -> Result<Vec<Option<&'a SeenCan>>> {
    let invalid = |why: String| Error::new(Code::InvalidArgument, why);
    if let Some(name) = seen.cans.keys().find(|name| !cans.iter().any(|c| c.name == *name)) {
        return Err(invalid(format!("--seen tells of {name}, and the index has no can {name} whose newest version has a recipe")));
    }
    cans.iter()
        .map(|c| match seen.cans.get(c.name) {
            None if !c.stopped() => Err(invalid(format!("--seen tells nothing of {}, whose newest version has a recipe", c.name))),
            s => Ok(s),
        })
        .collect()
}
