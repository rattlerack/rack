//! The command line, read against the table of commands, and what `--input` adds to it.

use std::collections::{BTreeMap, BTreeSet};

use rack_failure::{Code, Error, Result};
use rack_schema::{Mode, Value, parse as parse_json};
use rack_terminal::{Asked, ColorChoice, ProgressChoice};

use crate::commands::{Command, Many, Topic, group, members};

/// The most bytes `--input` reads.
const MAX_INPUT: usize = 1 << 20;

/// The flags every command takes.
#[derive(Debug, Clone, Default)]
pub struct Global {
    pub asked: Asked,
    pub color: ColorChoice,
    pub offline: bool,
    /// The file `--input` names, `-` for stdin.
    pub input: Option<String>,
}

/// A command with what it was given.
#[derive(Debug, Clone)]
pub struct Line {
    pub command: &'static Command,
    values: BTreeMap<&'static str, Vec<String>>,
    switches: BTreeSet<&'static str>,
    /// The arguments after `--`.
    pub rest: Vec<String>,
}

/// What a command line asks for.
#[derive(Debug, Clone)]
pub enum Asks {
    Version,
    Help(Topic),
    Run(Line),
}

/// A command line, read: the flags every command takes, even when the rest is refused; the command,
/// as far as it is known; and what is asked for.
pub struct Parsed {
    pub global: Global,
    pub command: Option<&'static Command>,
    pub asks: Result<Asks>,
}

fn invalid(message: impl Into<String>) -> Error {
    Error::new(Code::InvalidArgument, message)
}

fn quote(s: &str) -> String {
    rack_publish::go_quote(s)
}

/// Reads a command line. Every command's flags may stand anywhere before `--`; `--version` is
/// rack's own only before a command, since `rack info` has one.
pub fn parse(args: &[String]) -> Parsed {
    let mut p = Reading::default();
    let read = p.read(args);
    let asks = read.and_then(|()| p.asks());
    Parsed { global: p.global, command: p.command, asks }
}

#[derive(Default)]
struct Reading {
    global: Global,
    command: Option<&'static Command>,
    /// The words before a command is known, then its arguments.
    words: Vec<String>,
    values: BTreeMap<&'static str, Vec<String>>,
    switches: BTreeSet<&'static str>,
    rest: Option<Vec<String>>,
    help: bool,
    version: bool,
}

impl Reading {
    /// Reads every argument, and returns the first that is refused: `--json` counts wherever it is.
    fn read(&mut self, args: &[String]) -> Result<()> {
        let mut refused = Ok(());
        let mut i = 0;
        while i < args.len() {
            if args[i] == "--" {
                self.rest = Some(args[i + 1..].to_vec());
                break;
            }
            let (took, r) = self.word(&args[i], args.get(i + 1));
            refused = refused.and(r);
            i += took;
        }
        refused
    }

    /// Reads one argument, with the next when it is a flag's value, and returns how many it took.
    fn word(&mut self, word: &str, next: Option<&String>) -> (usize, Result<()>) {
        if !word.starts_with('-') || word == "-" {
            return (1, self.plain(word));
        }
        let (name, inline) = match word.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (word, None),
        };
        let long = name.strip_prefix("--").unwrap_or("");
        // The value of a flag that takes one: after its =, or the next argument.
        let mut took = 1;
        let mut value = || match inline.clone().or_else(|| {
            took = 2;
            next.cloned()
        }) {
            Some(v) => Ok(v),
            None => Err(invalid(format!("{name} needs a value"))),
        };
        if let Some(flag) = self.command.and_then(|c| c.flag(long)) {
            let r = match flag.value {
                Some(_) => value().and_then(|v| match self.values.insert(flag.name, vec![v]) {
                    None => Ok(()),
                    Some(_) => Err(invalid(format!("{name} is given twice"))),
                }),
                None if inline.is_some() => Err(invalid(format!("{name} takes no value"))),
                None if !self.switches.insert(flag.name) => Err(invalid(format!("{name} is given twice"))),
                None => Ok(()),
            };
            return (took, r);
        }
        let r = match name {
            "--progress" => value().and_then(|v| {
                self.global.asked.progress = match v.as_str() {
                    "auto" => ProgressChoice::Auto,
                    "live" => ProgressChoice::Live,
                    "plain" => ProgressChoice::Plain,
                    "none" => ProgressChoice::None,
                    _ => return Err(invalid(format!("--progress is auto, live, plain or none, not {}", quote(&v)))),
                };
                Ok(())
            }),
            "--color" => value().and_then(|v| {
                self.global.color = match v.as_str() {
                    "auto" => ColorChoice::Auto,
                    "always" => ColorChoice::Always,
                    "never" => ColorChoice::Never,
                    _ => return Err(invalid(format!("--color is auto, always or never, not {}", quote(&v)))),
                };
                Ok(())
            }),
            "--input" => value().and_then(|v| match self.global.input.replace(v) {
                None => Ok(()),
                Some(_) => Err(invalid("--input is given twice")),
            }),
            _ => {
                let on = match name {
                    "--json" => &mut self.global.asked.json,
                    "--no-input" => &mut self.global.asked.no_input,
                    "--offline" => &mut self.global.offline,
                    "-v" => &mut self.global.asked.verbose,
                    "-q" => &mut self.global.asked.quiet,
                    "--help" | "-h" => &mut self.help,
                    "--version" if self.words.is_empty() && self.command.is_none() => &mut self.version,
                    _ => return (1, Err(invalid(format!("unknown flag {}", quote(word))))),
                };
                *on = true;
                if inline.is_some() { Err(invalid(format!("{name} takes no value"))) } else { Ok(()) }
            }
        };
        (took, r)
    }

    /// A word that is no flag: the command's name, or an argument of its.
    fn plain(&mut self, word: &str) -> Result<()> {
        self.words.push(word.to_string());
        if self.command.is_some() {
            return Ok(());
        }
        let name = self.words.join(" ");
        if let Some(c) = Command::named(&name) {
            self.command = Some(c);
            self.words.clear();
        } else if self.words.len() > 1 || group(&name).is_none() {
            // What stands after it is not looked at as a command again.
            let known = match (self.words.len(), group(&self.words[0])) {
                (2, Some(g)) => Some(format!("{g} has {}", members(g).filter_map(|c| c.name.split_once(' ')).map(|(_, n)| n).collect::<Vec<_>>().join(", "))),
                (1, _) => None,
                _ => return Ok(()),
            };
            let e = invalid(format!("unknown command {}", quote(&name)));
            return Err(match known {
                Some(known) => e.hint(known),
                None => e.hint("`rack --help` lists the commands"),
            });
        }
        Ok(())
    }

    fn asks(&mut self) -> Result<Asks> {
        if self.version {
            return if self.command.is_none() && self.words.is_empty() && !self.help { Ok(Asks::Version) } else { Err(invalid("--version takes no command")) };
        }
        let Some(command) = self.command else {
            let g = self.words.first().and_then(|w| group(w));
            return match (g, self.help) {
                (Some(g), true) => Ok(Asks::Help(Topic::Group(g))),
                (Some(g), false) => Err(invalid(format!("{g} needs a command: {}", members(g).filter_map(|c| c.name.split_once(' ')).map(|(_, n)| n).collect::<Vec<_>>().join(", "))).hint(format!("`rack {g} --help` says what each does"))),
                (None, true) => Ok(Asks::Help(Topic::Rack)),
                (None, false) => Err(invalid("no command given").hint("`rack --help` lists the commands")),
            };
        };
        if self.help {
            return Ok(Asks::Help(Topic::Command(command)));
        }
        if self.global.offline && !command.offline {
            return Err(invalid(format!("--offline is not allowed with {}", command.name)));
        }
        if self.global.asked.json && !command.json {
            return Err(invalid(format!("{} takes no --json: the program owns stdout", command.name)));
        }
        if self.rest.is_some() && !command.rest {
            return Err(invalid(format!("{} takes no arguments after --", command.name)));
        }
        let mut line = Line { command, values: std::mem::take(&mut self.values), switches: std::mem::take(&mut self.switches), rest: self.rest.take().unwrap_or_default() };
        line.place(std::mem::take(&mut self.words))?;
        Ok(Asks::Run(line))
    }
}

impl Line {
    /// Gives each argument that stands by its place its field.
    fn place(&mut self, words: Vec<String>) -> Result<()> {
        let given = words.len();
        let mut words = words.into_iter();
        for p in self.command.params {
            let mine: Vec<String> = match p.many {
                Many::Any | Many::Several => words.by_ref().collect(),
                Many::One | Many::Optional => words.by_ref().take(1).collect(),
            };
            if !mine.is_empty() {
                self.values.insert(p.field, mine);
            }
        }
        if words.next().is_some() {
            let takes = match self.command.params.len() {
                0 => "no argument".to_string(),
                1 => "one argument".to_string(),
                n => format!("{n} arguments"),
            };
            return Err(invalid(format!("{} takes {takes}, got {given}", self.command.name)));
        }
        Ok(())
    }

    /// Adds what an `--input` object gives, its fields named as the help names the command's
    /// arguments and flags. What the command line gives already is refused.
    pub fn take(&mut self, input: &[u8]) -> Result<()> {
        let v = parse_json(input, Mode::Strict, MAX_INPUT).map_err(|e| Error::wrap(Code::InvalidArgument, e, "--input is not the JSON that rack reads"))?;
        let Value::Object(fields) = v else {
            return Err(invalid(format!("--input is {}, not an object", kind(&v))));
        };
        for m in fields {
            let name = m.name.as_str();
            let bad = |want: &str| invalid(format!("--input: {name} is {}, not {want}", kind(&m.value))).with("field", name);
            let text = |v: &Value, want: &str| match v {
                Value::String(s) => Ok(s.clone()),
                _ => Err(bad(want)),
            };
            let texts = |v: &Value| match v {
                Value::Array(items) => items.iter().map(|v| text(v, "a list of strings")).collect::<Result<Vec<_>>>(),
                _ => Err(bad("a list of strings")),
            };
            let twice = || invalid(format!("{name} is given by --input and on the command line")).with("field", name);
            let command = self.command;
            if let Some(p) = command.params.iter().find(|p| p.field == name) {
                let given = if matches!(p.many, Many::Any | Many::Several) { texts(&m.value)? } else { vec![text(&m.value, "a string")?] };
                if self.values.insert(p.field, given).is_some() {
                    return Err(twice());
                }
            } else if let Some(f) = command.flag(name) {
                match (f.value, &m.value) {
                    (Some(_), v) => {
                        if self.values.insert(f.name, vec![text(v, "a string")?]).is_some() {
                            return Err(twice());
                        }
                    }
                    (None, Value::Bool(on)) => {
                        if self.switches.contains(f.name) {
                            return Err(twice());
                        }
                        if *on {
                            self.switches.insert(f.name);
                        }
                    }
                    (None, _) => return Err(bad("true or false")),
                }
            } else if command.rest && name == "args" {
                if !self.rest.is_empty() {
                    return Err(twice());
                }
                self.rest = texts(&m.value)?;
            } else {
                let mut known: Vec<&str> = command.params.iter().map(|p| p.field).chain(command.listed().map(|f| f.name)).collect();
                if command.rest {
                    known.push("args");
                }
                let takes = if known.is_empty() { "nothing".to_string() } else { known.join(", ") };
                return Err(invalid(format!("--input: {} takes no {name}: it takes {takes}", command.name)).with("field", name));
            }
        }
        Ok(())
    }

    /// The value of a field that takes one.
    pub fn one(&self, field: &str) -> Option<&str> {
        self.all(field).first().map(String::as_str)
    }

    pub fn all(&self, field: &str) -> &[String] {
        self.values.get(field).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn on(&self, switch: &str) -> bool {
        self.switches.contains(switch)
    }

    /// The line that gives this, and `more`, without a question.
    pub fn words(&self, more: &[(&'static str, String)]) -> String {
        let mut words = vec!["rack".to_string(), self.command.name.to_string()];
        // A name alone, of which the version was asked for, is in the answer.
        let whole = |v: &&String| !more.iter().any(|(_, a)| a.strip_prefix(v.as_str()).is_some_and(|rest| rest.starts_with('@')));
        let given = |field: &str| self.all(field).iter().filter(whole).cloned().chain(more.iter().filter(|(f, _)| *f == field).map(|(_, v)| v.clone())).collect::<Vec<_>>();
        for p in self.command.params {
            words.extend(given(p.field).iter().map(|v| shell(v)));
        }
        for f in self.command.flags {
            match f.value {
                Some(_) => words.extend(given(f.name).iter().map(|v| format!("--{} {}", f.name, shell(v)))),
                None if self.on(f.name) || more.iter().any(|(n, _)| *n == f.name) => words.push(format!("--{}", f.name)),
                None => {}
            }
        }
        if !self.rest.is_empty() {
            words.push("--".into());
            words.extend(self.rest.iter().map(|v| shell(v)));
        }
        words.join(" ")
    }
}

fn kind(v: &Value) -> String {
    let kind = v.kind().to_string();
    format!("{} {kind}", if kind.starts_with(['a', 'o']) { "an" } else { "a" })
}

/// A word as a shell reads it back.
fn shell(word: &str) -> String {
    if !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || "_-./@=:,+%".contains(c)) { word.to_string() } else { format!("'{}'", word.replace('\'', r"'\''")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(args: &[&str]) -> Result<Line> {
        match parse(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>()).asks? {
            Asks::Run(line) => Ok(line),
            other => panic!("{args:?} asks for {other:?}"),
        }
    }

    #[test]
    fn flags_stand_anywhere_and_take_values_either_way() {
        for args in [&["init", "x", "--kind", "bin", "--toolchain=0.1.0"][..], &["--color", "never", "init", "--kind=bin", "--toolchain", "0.1.0", "x", "-q"]] {
            let l = line(args).unwrap();
            assert_eq!((l.one("name"), l.one("kind"), l.one("toolchain")), (Some("x"), Some("bin"), Some("0.1.0")), "{args:?}");
        }
        let p = parse(&["--json".into(), "lock".into(), "--bogus".into(), "--offline".into()]);
        assert!(p.global.asked.json && p.global.offline && p.asks.is_err(), "the flags after one that is refused still count");
    }

    #[test]
    fn input_gives_what_the_line_does_not() {
        let mut l = line(&["add"]).unwrap();
        l.take(br#"{"cans":["a@1.0.0","b@2.0.0"]}"#).unwrap();
        assert_eq!(l.all("cans"), ["a@1.0.0", "b@2.0.0"]);
        let mut l = line(&["run"]).unwrap();
        l.take(br#"{"member":"app","args":["-x"]}"#).unwrap();
        assert_eq!((l.one("member"), l.rest.as_slice()), (Some("app"), &["-x".to_string()][..]));
        let mut l = line(&["lock"]).unwrap();
        l.take(br#"{"regenerate":true}"#).unwrap();
        assert!(l.on("regenerate"));
    }

    #[test]
    fn input_names_the_field_it_refuses() {
        for (args, input, why) in [
            (&["add"][..], r#"{"can":["a@1.0.0"]}"#, "add takes no can: it takes cans"),
            (&["add"], r#"{"cans":"a@1.0.0"}"#, "cans is a string, not a list of strings"),
            (&["add"], r#"{"cans":[1]}"#, "cans is an array, not a list of strings"),
            (&["init", "x"], r#"{"name":"y"}"#, "name is given by --input and on the command line"),
            (&["init"], r#"{"kind":true}"#, "kind is a boolean, not a string"),
            (&["lock"], r#"{"regenerate":"yes"}"#, "regenerate is a string, not true or false"),
            (&["deps"], r#"{"x":1}"#, "deps takes no x: it takes nothing"),
            (&["deps"], "[]", "not an object"),
            (&["deps"], "{", "not the JSON"),
            (&["init"], r#"{"name":"x","name":"y"}"#, "not the JSON"),
        ] {
            let e = line(args).unwrap().take(input.as_bytes()).unwrap_err();
            assert!(e.code == Code::InvalidArgument && e.to_string().contains(why), "{input}: {e}");
        }
    }

    #[test]
    fn the_line_that_asks_nothing_can_be_typed() {
        let l = line(&["init"]).unwrap();
        assert_eq!(l.words(&[("name", "frames".into()), ("kind", "bin".into())]), "rack init frames --kind bin");
        let l = line(&["can", "prepare"]).unwrap();
        assert_eq!(l.words(&[("out", "../my cans/it's".into())]), r"rack can prepare --out '../my cans/it'\''s'");
        assert_eq!(line(&["add", "a@1.0.0", "b"]).unwrap().words(&[("cans", "b@2.0.0".into())]), "rack add a@1.0.0 b@2.0.0");
        assert_eq!(line(&["self", "uninstall"]).unwrap().words(&[("yes", String::new())]), "rack self uninstall --yes");
    }
}
