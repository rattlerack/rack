//! The promoted toolchains, as the commands meet them: which one `rack setup` and `rack init` take, `rack toolchain update` and `list`, and the
//! line that says once a day that there is a newer one. `rack_release::act` and `tell_promoted` decide, after the Lean model.

use rack_failure::{Code, Error, Result};
use rack_progress::Progress;
use rack_release::{Act, Here, Moment, Setting, Version, act, decline, declined, note_promoted};
use rack_schema::Time;
use rack_terminal::{Choice, Paint};
use rack_toolchain::{ListResult, Manager, Promotions};
use rack_trust::{Catalog, Kept, Place, Promoted};

use crate::Context;
use crate::json::J;
use crate::speak::{Answer, Session};

/// The toolchain that a command goes on with.
pub(crate) struct Chosen {
    pub id: String,
    /// It becomes the default.
    pub default: bool,
    /// The newest catalog, where it was fetched with the promotion list.
    pub catalog: Option<Catalog>,
}

fn version(id: &str) -> Result<Version> {
    Version::parse(id).map_err(|why| Error::new(Code::Internal, format!("a checked toolchain id does not read: {why}")))
}

/// What is known here, by this list.
fn here(m: &Manager, list: Option<&Promoted>) -> Result<Here> {
    let own = m.default_toolchain()?;
    Ok(Here {
        withdrawn: own.as_deref().zip(list).is_some_and(|(own, list)| list.withdrawn(own)),
        own: own.as_deref().map(version).transpose()?,
        promoted: list.and_then(Promoted::current).map(|e| version(&e.toolchain)).transpose()?,
        declined: declined(&m.dirs.promoted_state()),
    })
}

/// The promoted toolchain that this rack cannot use, and why.
fn waiting(list: Option<&Promoted>) -> Option<String> {
    let list = list?;
    let e = list.waits()?;
    Some(format!("toolchain {} is promoted, and {}", e.toolchain, list.client().lacks(e)?))
}

/// The refusal of a command that needs a promoted toolchain where there is none: rack guesses none.
fn none_promoted(p: &Promotions, how: &str) -> Error {
    let message = match (&p.why, waiting(p.list.as_deref())) {
        (_, Some(waits)) => format!("no toolchain that this rack can use is promoted for this computer: {waits}"),
        (Some(why), None) if p.list.is_none() => return Error::new(why.code, format!("rack does not know which toolchain is promoted for this computer: {why}")).hint(how),
        _ => "no toolchain is promoted for this computer".into(),
    };
    Error::new(Code::ToolchainMissing, message).hint(how)
}

/// What is said of the user's default, where it was taken back.
fn taken_back(list: Option<&Promoted>, own: Option<Version>) -> Option<String> {
    let own = own?.to_string();
    match list?.place(&own) {
        Place::TakenBack(reason) => Some(format!("toolchain {own}, your default, was taken back: {reason}")),
        _ => None,
    }
}

/// Asks whether the promoted toolchain is to take the place of the user's. Who keeps the own one is not told of that toolchain again.
fn confirmed(s: &Session, m: &Manager, h: Here, list: Option<&Promoted>, p: Version) -> Result<bool> {
    let own = h.own.expect("only somebody who has a default is asked");
    taken_back(list, h.own).into_iter().for_each(|said| s.progress.note(said));
    let keep = Choice { value: own.to_string(), what: "keep your default".into() };
    let take = Choice { value: p.to_string(), what: "the promoted toolchain: install it, and make it the default for new projects".into() };
    let take = s.confirm("the default toolchain", keep, take)?.expect("a person is there to answer");
    if !take {
        decline(&m.dirs.promoted_state(), p)?;
    }
    Ok(take)
}

/// What a setup or a new project goes on with, by these lists.
fn chosen(s: &Session, moment: Moment, p: Promotions, how: &str) -> Result<Chosen> {
    let (m, list) = (s.manager()?, p.list.as_deref());
    let h = here(m, list)?;
    let (toolchain, default) = match act(moment, s.asks(), false, h) {
        Act::Take(p) => (Some(p), true),
        Act::Ask(p) if confirmed(s, m, h, list, p)? => (Some(p), true),
        Act::Ask(_) | Act::Keep => (h.own, false),
        Act::Stop => return Err(none_promoted(&p, how)),
        Act::Unanswered(_) => return Err(Error::new(Code::Internal, "a setup or a new project asks nobody who is not there")),
    };
    Ok(Chosen { id: toolchain.expect("the promoted toolchain or the default").to_string(), default, catalog: p.catalog })
}

/// The toolchain that `rack setup` installs where none is named. A list that cannot be had keeps nobody from going on with a default.
pub(crate) fn for_setup(s: &Session) -> Result<Chosen> {
    let m = s.manager()?;
    let p = m.promotions(s.ctx.cancel, s.global.offline)?;
    let own = m.default_toolchain()?;
    if let Some(own) = &own {
        let with = format!("rack goes on with toolchain {own}, your default");
        if let Some(said) = p.not_had() {
            s.progress.note(format!("{said}. {with}"));
        } else if p.list.as_ref().is_some_and(|l| l.current().is_none()) {
            s.progress.note(format!("{}. {with}", waiting(p.list.as_deref()).unwrap_or("no toolchain is promoted for this computer".into())));
        }
    }
    chosen(s, Moment::Setup, p, "`rack setup --toolchain ID` installs a toolchain by its number, and `rack setup --toolchain none` rack alone")
}

/// The toolchain of a new project that names none: the default, or the promoted one. Only who has no default needs the newest list now.
pub(crate) fn for_init(s: &Session) -> Result<Chosen> {
    let m = s.manager()?;
    let p = m.promotions(s.ctx.cancel, m.default_toolchain()?.is_some())?;
    chosen(s, Moment::Init, p, "`rack init --toolchain ID` takes a toolchain by its number")
}

/// Has the promoted toolchain take the place of the user's default.
pub(crate) fn update(s: &Session) -> Result<Answer> {
    let (m, cancel) = (s.manager()?, s.ctx.cancel);
    let p = m.promotions(cancel, false)?;
    let list = p.list.as_deref();
    let h = here(m, list)?;
    if list.is_some() {
        p.not_had().into_iter().for_each(|said| s.progress.note(said));
    }
    let take = match act(Moment::Update, s.asks(), s.line.on("yes"), h) {
        Act::Take(p) => Some(p),
        Act::Ask(p) => confirmed(s, m, h, list, p)?.then_some(p),
        Act::Unanswered(p) => {
            let own = h.own.expect("only somebody who has a default has to answer");
            taken_back(list, h.own).into_iter().for_each(|said| s.progress.note(said));
            return Err(Error::new(Code::InvalidArgument, format!("toolchain {p} is promoted, and your default is {own}")).hint("`rack toolchain update --yes` installs it, and makes it the default for new projects"));
        }
        Act::Keep => None,
        Act::Stop => return Err(none_promoted(&p, "`rack toolchain install ID` installs a toolchain by its number, and `rack toolchain list` shows each")),
    };
    let (was, promoted) = (h.own.map(|v| v.to_string()), h.promoted.map(|v| v.to_string()));
    let now = match take {
        Some(toolchain) => {
            let id = toolchain.to_string();
            match &p.catalog {
                Some(cat) => m.install_by(cancel, &id, cat)?,
                // The newest could not be had a moment ago, and an install needs it.
                None => m.install(cancel, &id)?,
            };
            m.set_default_by(cancel, &id, p.catalog.as_ref())?;
            Some(id)
        }
        None => was.clone(),
    };
    let did = match (&take, &was) {
        (Some(p), None) => format!("installed toolchain {p}, the default for new projects"),
        (Some(p), Some(was)) => format!("installed toolchain {p}, the default for new projects in place of {was}"),
        (None, Some(was)) if was == promoted.as_ref().expect("a promoted toolchain") => format!("toolchain {was} is the promoted one, and your default"),
        (None, was) => format!("toolchain {} stays the default, and {} is the promoted one", was.as_deref().expect("a default that is kept"), promoted.as_deref().expect("a promoted toolchain")),
    };
    let a = Answer::did(J::obj([("default", J::opt(&now)), ("was", J::opt(&was)), ("promoted", J::opt(&promoted)), ("needsNewerRack", needs_newer(list))]), did);
    let a = match (&take, &was) {
        (Some(_), Some(was)) => a.more(format!("a project keeps the toolchain that it names: `rack toolchain use ID` and `rack lock` in it change that. {was} stays installed for those, and `rack toolchain remove {was}` removes it")),
        _ => a,
    };
    Ok(waiting(list).into_iter().fold(a, Answer::more))
}

/// The promoted toolchain that only a newer rack can use, or null.
fn needs_newer(list: Option<&Promoted>) -> J {
    list.and_then(Promoted::waits).map_or(J::Null, |e| J::obj([("toolchain", J::str(&e.toolchain)), ("rack", J::str(e.rack.to_string())), ("needs", J::strs(&e.needs))]))
}

pub(crate) fn list(s: &Session) -> Result<Answer> {
    let res = s.manager()?.list(s.ctx.cancel, s.global.offline)?;
    Ok(Answer::shows(list_json(&res), list_text(&res, s)))
}

/// What a toolchain is among the promoted ones, as `--json` has it, or null without a list.
fn place_json(place: &Option<Place>) -> J {
    place.as_ref().map_or(J::Null, |p| J::str(match p {
        Place::Never => "not promoted",
        Place::Promoted => "promoted",
        Place::Was => "was promoted",
        Place::Waits => "needs a newer rack",
        Place::TakenBack(_) => "taken back",
    }))
}

fn list_json(res: &ListResult) -> J {
    let reason = |p: &Option<Place>| match p {
        Some(Place::TakenBack(reason)) => J::str(reason),
        _ => J::Null,
    };
    let installed = res.installed.iter().map(|t| {
        J::obj([("id", J::str(&t.id)), ("target", J::str(&t.target)), ("status", J::str(&t.status)), ("default", J::Bool(t.default)), ("sha256", J::str(&t.sha256)), ("promotion", place_json(&t.place)), ("takenBack", reason(&t.place))])
    });
    let mut members = vec![("installed".to_string(), J::Arr(installed.collect()))];
    if let Some(available) = &res.available {
        let of = available.iter().map(|t| J::obj([("id", J::str(&t.id)), ("status", J::str(&t.status)), ("promotion", place_json(&t.place)), ("takenBack", reason(&t.place))]));
        members.push(("available".into(), J::Arr(of.collect())));
    }
    members.push(("catalogSequence".into(), J::Int(res.catalog_sequence)));
    members.push(("promotionList".into(), res.promotions.list.as_ref().map_or(J::Null, |l| J::Int(l.listing.number))));
    members.push(("needsNewerRack".into(), needs_newer(res.promotions.list.as_deref())));
    J::Obj(members)
}

/// Each published toolchain on a line, the newest first, the installed ones among them.
fn list_text(res: &ListResult, s: &Session) -> String {
    let list = res.promotions.list.as_deref();
    let said = |place: &Option<Place>| {
        Some(match place.as_ref()? {
            Place::Never => "not promoted".to_string(),
            Place::Promoted => "promoted".into(),
            Place::Was => "was promoted".into(),
            Place::Waits => format!("promoted, and {}", list.and_then(|l| l.client().lacks(l.waits()?))?),
            Place::TakenBack(reason) => format!("taken back: {reason}"),
        })
    };
    let status = |status: &str| (status != "active").then(|| status.to_string());
    let mut lines: Vec<(&str, bool, Vec<String>)> = vec![];
    for t in &res.installed {
        let more = if s.verbose() { vec![t.target.clone(), t.sha256.clone()] } else { vec![] };
        lines.push((&t.id, t.default, [Some("installed".to_string()), said(&t.place), status(&t.status)].into_iter().flatten().chain(more).collect()));
    }
    for t in res.available.iter().flatten().filter(|t| !res.installed.iter().any(|i| i.id == t.id)) {
        lines.push((&t.id, false, [Some("published".to_string()), said(&t.place), status(&t.status)].into_iter().flatten().collect()));
    }
    lines.sort_by(|a, b| rack_schema::compare_versions(b.0, a.0));
    let wide = lines.iter().map(|l| l.0.len()).max().unwrap_or(0);
    let mut b = if res.installed.is_empty() { "no toolchain is installed\n".to_string() } else { String::new() };
    for (id, default, says) in &lines {
        let mark = if *default { "*" } else { " " };
        b.push_str(&format!("{mark} {}{}  {}\n", s.styles.out.paint(Paint::Name, id), " ".repeat(wide - id.len()), says.join(", ")));
    }
    if s.global.offline {
        b.push_str(&format!("by cached catalog {}; offline, rack cannot learn of later promotions and revocations\n", res.catalog_sequence));
    } else if res.available.iter().flatten().next().is_none() {
        b.push_str(&format!("catalog {} lists no toolchain for this computer\n", res.catalog_sequence));
    }
    res.promotions.not_had().into_iter().for_each(|said| b.push_str(&format!("{said}\n")));
    b
}

/// Words that end in a reason which somebody wrote, as a sentence: with a full stop, unless they have an end of their own.
fn sentence(said: &str) -> String {
    let said = said.trim_end();
    if said.ends_with(['.', '!', '?', '…']) { said.into() } else { format!("{said}.") }
}

/// What a command says once a day at a terminal of a newer promoted toolchain, by the list that rack took last.
pub(crate) fn daily_line(ctx: &Context, setting: Setting, now: Time) -> Option<String> {
    let m = (ctx.environment)(ctx.getenv, &Progress::default()).ok()?;
    let mut said = None;
    let found = note_promoted(&m.dirs.promoted_state(), setting, now, || {
        let Ok(Kept::Taken(list)) = m.kept_promotions() else { return None };
        let h = here(&m, Some(&list)).ok()?;
        said = Some((taken_back(Some(&list), h.own), h.own?));
        Some(h)
    })?;
    Some(match said? {
        (Some(back), _) => format!("{} `rack toolchain update` installs {found}, which is promoted", sentence(&back)),
        (None, own) => format!("toolchain {found} is promoted, and your default is {own}: run `rack toolchain update` to install it"),
    })
}

/// Has rack learn what is promoted now: once a day, in the background. What it could not learn today, it asks again tomorrow.
pub(crate) fn refresh(ctx: &Context) {
    if let Ok(m) = (ctx.environment)(ctx.getenv, &Progress::default()) {
        let _ = m.promotions(ctx.cancel, false);
    }
}
