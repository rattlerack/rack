//! Makes `spdx/table.gz`, what rack knows of the SPDX licence list, from checkouts of two repositories, each at the
//! version that [`SPDX_VERSION`] and [`FEDORA_VERSION`] name:
//!
//! - github.com/spdx/license-list-data, tag `v3.29.0`;
//! - gitlab.com/fedora/legal/fedora-license-data, tag `fedora-license-data-1.75-1`
//!   (commit e7676ee986caff7f5a4cacc8ef17894af7120139), whose data are under CC0-1.0.
//!
//!     cargo run -p rack-licenses --example spdx -- SPDX FEDORA crates/licenses/spdx/asks.txt crates/licenses/spdx/table.gz
//!
//! A licence is taken that the OSI has approved, the FSF calls free or Fedora allows for code. What Fedora allows for
//! content, documentation, fonts or firmware alone is not taken for that. [`BY_NAME`] has the few that none of the three
//! has. `asks.txt` names those of them that ask
//! something of whoever passes on a program, one on each line, which SPDX does not say.
//!
//! The registry's site reads the table too, for which licences ask something: gzip of lines, each of words parted by a
//! space, of which `L ID asks|free TEXTS` is a licence that is taken. A change of that form is a change of the site.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;

use rack_schema::{Mode, Value, parse};

/// The versions of the lists that the table is made from. Another one is another table, to be read before it is taken.
const SPDX_VERSION: &str = "3.29.0";
const FEDORA_VERSION: &str = "1.75";

/// Identifiers that Fedora allows and that name no licence: `any` of those that the OSI has approved.
const NO_LICENCE: &[&str] = &["any-OSI", "any-OSI-perl-modules"];

/// Open-source licences that none of the three has, each with why it is taken.
const BY_NAME: &[(&str, &str)] = &[
    // Fedora has libpng-2.0 alone, which libpng has been under since 1.6.36.
    ("Libpng", "zlib's terms, with the names of libpng's authors: of libpng before 1.6.36, which is in Debian main and shipped with every system"),
];

/// The licences that Fedora allows for code, by their SPDX identifiers. An expression of several, or one of Fedora's own
/// names, is no licence of the SPDX list.
fn allowed_by_fedora(checkout: &Path) -> BTreeSet<String> {
    let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    let spec = read(&checkout.join("fedora-license-data.spec"));
    let version = spec.lines().find_map(|l| l.strip_prefix("Version:")).map(str::trim);
    assert_eq!(version, Some(FEDORA_VERSION), "the version of Fedora's list");
    let mut allowed = BTreeSet::new();
    for file in std::fs::read_dir(checkout.join("data")).unwrap() {
        let path = file.unwrap().path();
        if path.extension().is_none_or(|e| e != "toml") {
            continue;
        }
        let doc = toml_edit::Document::parse(read(&path)).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let status = doc["license"]["status"].as_array().unwrap_or_else(|| panic!("{} has no status", path.display()));
        if status.iter().any(|s| s.as_str() == Some("allowed")) {
            allowed.insert(doc["license"]["expression"].as_str().unwrap().to_string());
        }
    }
    allowed.retain(|id| !NO_LICENCE.contains(&id.as_str()));
    allowed
}

/// The most that a place takes, as `src/text.rs` has it.
const MAX_PLACE: usize = 1000;

/// The addresses that the Free Software Foundation has given in its licences' texts, which it has changed over the
/// years in texts that are otherwise the same.
const ADDRESSES: &[&str] = &[
    "",
    "fsf.org",
    "675 Mass Ave, Cambridge, MA 02139, USA",
    "59 Temple Place, Suite 330, Boston, MA 02111-1307 USA",
    "59 Temple Place - Suite 330, Boston, MA 02111-1307, USA",
    "51 Franklin St, Fifth Floor, Boston, MA 02110-1301 USA",
    "51 Franklin Street, Fifth Floor, Boston, MA 02110-1301, USA",
    "31 Milk Street # 960789 Boston, MA 02196 USA",
];

fn json(path: &Path) -> Value {
    let data = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    parse(&data, Mode::IJson, 0).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn field<'a>(v: &'a Value, name: &str) -> Option<&'a Value> {
    match v {
        Value::Object(members) => members.iter().find(|m| m.name == name).map(|m| &m.value),
        _ => None,
    }
}

fn text<'a>(v: &'a Value, name: &str) -> &'a str {
    match field(v, name) {
        Some(Value::String(s)) => s,
        other => panic!("{name} is {other:?}"),
    }
}

fn yes(v: &Value, name: &str) -> bool {
    matches!(field(v, name), Some(Value::Bool(true)))
}

fn list<'a>(v: &'a Value, name: &str) -> &'a [Value] {
    match field(v, name) {
        Some(Value::Array(items)) => items,
        other => panic!("{name} is {other:?}"),
    }
}

/// A choice of these, without those that are the same.
fn any(of: impl IntoIterator<Item = String>) -> String {
    let of: BTreeSet<String> = of.into_iter().collect();
    match of.len() {
        0 => String::new(),
        1 => of.into_iter().next().unwrap(),
        _ => format!("{{{}}}", of.into_iter().collect::<Vec<_>>().join("|")),
    }
}

/// The patterns of SPDX's templates, which are regular expressions, as parts over letters and digits.
struct Pattern<'a> {
    of: &'a str,
    rest: std::iter::Peekable<std::str::Chars<'a>>,
}

impl Pattern<'_> {
    fn read(of: &str) -> String {
        let mut p = Pattern { of, rest: of.chars().peekable() };
        let out = p.choice();
        assert!(p.rest.peek().is_none(), "{of:?} was not read to its end");
        out
    }

    fn choice(&mut self) -> String {
        let mut of = vec![self.sequence()];
        while self.rest.next_if_eq(&'|').is_some() {
            of.push(self.sequence());
        }
        any(of)
    }

    fn sequence(&mut self) -> String {
        // Literal text is gathered whole, since `©` and an address are written otherwise over letters and digits.
        let (mut out, mut literal) = (String::new(), String::new());
        while let Some(&c) = self.rest.peek() {
            if c == '|' || c == ')' {
                break;
            }
            self.rest.next();
            // An atom over letters and digits, and whether it is a wildcard.
            let (atom, wild) = match c {
                '(' => {
                    let inner = self.choice();
                    assert_eq!(self.rest.next(), Some(')'), "{:?}", self.of);
                    (inner, false)
                }
                '[' => {
                    let class: String = std::iter::from_fn(|| self.rest.next_if(|c| *c != ']')).collect::<String>().replace("\\[", "");
                    // `[\[\(]` and `[\]\)]` hold brackets of their own, which are no letters.
                    if class.ends_with('\\') {
                        while self.rest.next().is_some_and(|c| c != ']') {}
                    } else {
                        assert_eq!(self.rest.next(), Some(']'), "{:?}", self.of);
                    }
                    if class == "0-9" {
                        ("#".to_string(), false)
                    } else {
                        let plain = if class.contains('\\') { String::new() } else { class };
                        (any(plain.chars().map(|c| if c.is_alphanumeric() { c.to_lowercase().to_string() } else { String::new() })), false)
                    }
                }
                '\\' => match self.rest.next() {
                    Some('s') => (String::new(), false),
                    Some(c) if !c.is_alphanumeric() => {
                        literal.push(c);
                        (String::new(), false)
                    }
                    other => panic!("{other:?} after a backslash in {:?}", self.of),
                },
                '.' => (String::new(), true),
                c => {
                    // A quantifier after a letter is that letter's alone.
                    if matches!(self.rest.peek(), Some('?' | '*' | '+' | '{')) { (rack_licenses::letters(&c.to_string()), false) } else {
                        literal.push(c);
                        continue;
                    }
                }
            };
            let most = match self.rest.peek() {
                Some('?') => { self.rest.next(); Some((0, 1)) }
                Some('*') => { self.rest.next(); Some((0, MAX_PLACE)) }
                Some('+') => { self.rest.next(); Some((1, MAX_PLACE)) }
                Some('{') => {
                    self.rest.next();
                    let range: String = std::iter::from_fn(|| self.rest.next_if(|c| *c != '}')).collect();
                    self.rest.next();
                    let (a, b) = range.split_once(',').unwrap_or((&range, &range));
                    Some((a.parse().unwrap(), b.parse().unwrap()))
                }
                _ => None,
            };
            if atom.is_empty() && !wild {
                // Punctuation or white space, however often: it still parts words.
                literal.push(' ');
                continue;
            }
            out.push_str(&rack_licenses::letters(&std::mem::take(&mut literal)));
            match (wild, most) {
                // What is one character of punctuation at least is no letter at all.
                (true, most) => out.push_str(&format!("~{};", most.map_or(1, |m: (usize, usize)| m.1).min(MAX_PLACE))),
                (false, None | Some((1, 1))) => out.push_str(&atom),
                (false, Some(_)) if atom == "#" => out.push('#'),
                (false, Some((0, _))) => out.push_str(&any([atom, String::new()])),
                (false, Some(m)) => panic!("{atom:?} {m:?} times in {:?}", self.of),
            }
        }
        out + &rack_licenses::letters(&literal)
    }
}

/// A template of SPDX's over letters and digits.
fn template(of: &str) -> String {
    let addresses = any(ADDRESSES.iter().map(|a| rack_licenses::letters(a)));
    let mut stack = vec![(String::new(), String::new())];
    let mut rest = of;
    fn settle(top: &mut (String, String)) {
        let said = rack_licenses::letters(&std::mem::take(&mut top.1));
        top.0.push_str(&said);
    }
    loop {
        let tag = ["<<beginOptional", "<<endOptional>>", "<<var;"].iter().filter_map(|t| rest.find(t)).min();
        let Some(at) = tag else {
            stack.last_mut().unwrap().1.push_str(rest);
            break;
        };
        stack.last_mut().unwrap().1.push_str(&rest[..at]);
        rest = &rest[at..];
        settle(stack.last_mut().unwrap());
        if let Some(after) = rest.strip_prefix("<<endOptional>>") {
            let (inner, _) = stack.pop().unwrap();
            stack.last_mut().unwrap().0.push_str(&any([inner, String::new()]));
            rest = after;
        } else if rest.starts_with("<<beginOptional") {
            stack.push(Default::default());
            rest = &rest[rest.find(">>").unwrap() + 2..];
        } else {
            let end = rest.find("\">>").unwrap();
            let var = &rest[..end];
            let pattern = &var[var.find("\";match=\"").unwrap() + 9..];
            // A place takes no word that states terms, and SPDX's own text may have one there: that one, as it is.
            let original = &var[var.find("original=\"").unwrap() + 10..var.find("\";match=\"").unwrap()];
            let parts = if var.contains("name=\"freeSoftwareFoundationAddress\"") { addresses.clone() } else { any([Pattern::read(pattern), rack_licenses::letters(original)]) };
            stack.last_mut().unwrap().0.push_str(&parts);
            rest = &rest[end + 3..];
        }
    }
    assert_eq!(stack.len(), 1, "a part that may be left out is not closed");
    settle(&mut stack[0]);
    // The texts that give the address as their own words; and the newer ones, which say where the licence is to be read
    // instead of where to write for it.
    let foundation = rack_licenses::letters("Free Software Foundation, Inc.");
    let franklin = rack_licenses::letters("51 Franklin Street, Fifth Floor, Boston, MA 02110-1301 USA");
    let mut all = std::mem::take(&mut stack[0].0).replace(&format!("{foundation}{franklin}"), &format!("{foundation}{addresses}"));
    for name in ["Free Software Foundation, Inc.", "Free Software Foundation"] {
        let write = format!("{}{addresses}", rack_licenses::letters(&format!("write to the {name}")));
        all = all.replace(&write, &any([write.clone(), rack_licenses::letters("see <https://www.gnu.org/licenses/>")]));
    }
    all
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [checkout, fedora, asks, out] = &args[..] else { panic!("usage: spdx SPDX FEDORA ASKS OUT") };
    let dir = Path::new(checkout).join("json");
    let asks: BTreeSet<String> = std::fs::read_to_string(asks).unwrap().lines().filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_string).collect();
    let all = json(&dir.join("licenses.json"));
    assert_eq!(text(&all, "licenseListVersion"), SPDX_VERSION, "the version of SPDX's list");
    let mut lines = vec![format!("V {SPDX_VERSION} {FEDORA_VERSION}")];
    let fedora = allowed_by_fedora(Path::new(fedora));
    for (id, _) in BY_NAME {
        assert!(!fedora.contains(*id), "Fedora has {id} now: it need not be taken by name");
    }
    // Whether one of the three has it. `-or-later` gives all that `-only` does, and more.
    let taken = |l: &Value| {
        let id = text(l, "licenseId");
        let only = id.strip_suffix("-or-later").map(|base| format!("{base}-only"));
        yes(l, "isOsiApproved") || yes(l, "isFsfLibre") || fedora.contains(id) || BY_NAME.iter().any(|(name, _)| *name == id) || only.is_some_and(|only| fedora.contains(&only))
    };
    // -only and -or-later have one text, of which SPDX has two templates.
    let mut texts: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let (mut open, mut gone) = (BTreeSet::new(), Vec::new());
    for l in list(&all, "licenses") {
        let id = text(l, "licenseId");
        if yes(l, "isDeprecatedLicenseId") {
            gone.push(id);
        } else if taken(l) {
            let v = json(&dir.join(format!("details/{id}.json")));
            let mut t = text(&v, "standardLicenseTemplate");
            let key = id.strip_suffix("-only").or(id.strip_suffix("-or-later")).unwrap_or(id).to_string();
            let mut keys = key.clone();
            if key == "LGPL-3.0" {
                // It adds to the GPL 3, whose text SPDX has after it as one that may be left out. It may not here, and is a text
                // of its own, so that it can stand in a file of its own.
                t = &t[..t.find("<<beginOptional>>GNU GENERAL PUBLIC LICENSE").expect("the LGPL 3 has the GPL 3 after it")];
                keys.push_str(",GPL-3.0");
            }
            // SPDX's text of Python-2.0.1 has the word ACCEPT, a button's, which the template lacks, as that of Python-2.0 does.
            let (cwi, accept) = ("<<beginOptional>> CWI LICENSE", "<<beginOptional>> ACCEPT<<endOptional>><<beginOptional>> CWI LICENSE");
            let mended = t.replace(cwi, accept);
            assert_eq!(id.starts_with("Python-2.0"), mended != t, "{id}: the template that lacks a word is another one now");
            texts.entry(key).or_default().insert(template(&mended));
            lines.push(format!("L {id} {} {keys}", if asks.contains(id) { "asks" } else { "free" }));
            open.insert(id);
        } else {
            lines.push(format!("N {id}"));
        }
    }
    for id in gone {
        let base = id.trim_end_matches('+');
        let choices: Vec<String> = [format!("{base}-only"), format!("{base}-or-later")].into_iter().filter(|c| open.contains(c.as_str())).collect();
        lines.push(if choices.is_empty() { format!("W {id}") } else { format!("U {id} {}", choices.join(",")) });
    }
    for id in &asks {
        assert!(open.contains(id.as_str()), "asks.txt names {id}, which is no open licence of the list");
    }
    let all = json(&dir.join("exceptions.json"));
    for e in list(&all, "exceptions").iter().filter(|e| !yes(e, "isDeprecatedLicenseId")) {
        let id = text(e, "licenseExceptionId");
        let t = template(text(&json(&dir.join(format!("exceptions/{id}.json"))), "licenseExceptionTemplate"));
        assert!(texts.insert(id.to_string(), BTreeSet::from([t])).is_none(), "{id} is a licence and an exception");
        lines.push(format!("X {id} {id}"));
    }
    lines.extend(texts.iter().map(|(key, of)| format!("T {key} {}", any(of.iter().cloned()))));
    let mut gz = flate2::GzBuilder::new().mtime(0).write(Vec::new(), flate2::Compression::best());
    gz.write_all((lines.join("\n") + "\n").as_bytes()).unwrap();
    let data = gz.finish().unwrap();
    // SPDX's own text of each licence has to be known by the table made of its template.
    let table = rack_licenses::Table::read(&(lines.join("\n") + "\n"));
    let unknown: Vec<String> = open
        .iter()
        .filter_map(|id| {
            let v = json(&dir.join(format!("details/{id}.json")));
            let own = text(&v, "licenseText");
            let needed = table.texts(&rack_schema::Expr::parse(id).unwrap());
            let line = table.made_of(&needed, own.as_bytes()).err()?;
            Some(format!("{id}, line {line}: {:.100}", own.lines().nth(line - 1).unwrap_or_default()))
        })
        .collect();
    assert!(unknown.is_empty(), "{} texts are not known by their templates:\n{}", unknown.len(), unknown.join("\n"));
    std::fs::write(out, &data).unwrap();
    println!("{} licences taken, {} texts, {} bytes", open.len(), texts.len(), data.len());
}
