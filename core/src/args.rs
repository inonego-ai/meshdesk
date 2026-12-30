//! The command line: the sections of the program with their commands, and the words given to one, checked against what
//! it takes.

use std::io::Write;

/// The option every command has: the working folder.
pub const WORK: (&str, &str) = ("--work", "");

/// What a command has to say, or why it is refused.
pub type Answer = Result<Vec<String>, String>;

/// A command: its name, the words it takes in order, its options with a value (and the default), and its switches. A
/// last word that ends in `...` stands for all that are left.
pub struct Command {
    pub name: &'static str,
    pub words: &'static [&'static str],
    pub options: &'static [(&'static str, &'static str)],
    pub switches: &'static [&'static str],
    pub run: fn(&Args) -> Answer,
}

/// A section of the program: commands that belong together.
pub struct Section {
    /// The word in front of its commands. The first section has none.
    pub name: &'static str,
    /// What it is for, in a line.
    pub about: &'static str,
    pub usage: &'static str,
    pub commands: &'static [Command],
    /// Draws the marks of the section as the folder of that name is now, where they follow from what it holds. Marks of
    /// other sections show what a command found.
    pub marks: Option<fn(&str) -> Answer>,
}

/// Run the command that the program was started with, and print its report or why it was refused.
pub fn run(sections: &'static [Section]) {
    match answer(sections) {
        // The work is done by now, so a reader that stops listening does not matter.
        Ok(said) => drop(writeln!(std::io::stdout(), "{}", said.join("\n"))),
        Err(refusal) => {
            eprintln!("error: {refusal}");
            std::process::exit(1);
        }
    }
}

/// What stands in a text file, without the mark that some programs put in front.
pub fn text(path: &str) -> Result<String, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    Ok(text.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(text))
}

fn answer(sections: &'static [Section]) -> Answer {
    let words: Result<Vec<String>, _> = std::env::args_os().skip(1).map(|word| word.into_string()).collect();
    let words = words.map_err(|word| format!("'{}' is not readable as text", word.display()))?;
    let mut words = words.into_iter().peekable();
    let (first, others) = sections.split_first().expect("a program has a section");
    let named = others.iter().find(|section| words.peek().is_some_and(|word| word == section.name));
    if named.is_some() {
        words.next();
    }
    let section = named.unwrap_or(first);
    let words: Vec<String> = words.collect();
    let command = words.first().and_then(|name| section.commands.iter().find(|command| command.name == name));
    let usage = || {
        let mut usage = section.usage.to_string();
        if named.is_none() {
            usage += "\n\nsections with commands of their own:";
            for other in others {
                usage += &format!("\n  {:<35} {}", format!("{} --help", other.name), other.about);
            }
        }
        usage
    };
    match (command, words.first()) {
        _ if words.iter().any(|word| word == "--help" || word == "-h") => {
            Ok(vec![format!("{}\n", section.about), usage()])
        }
        (None, None) => Err(format!("a command is needed\n\n{}", usage())),
        (None, Some(word)) => {
            Err(format!("there is no command '{}'\n\n{}", format!("{} {word}", section.name).trim_start(), usage()))
        }
        (Some(command), _) => {
            Args::read(sections, section, command, words.into_iter().skip(1)).and_then(|args| (command.run)(&args))
        }
    }
}

pub struct Args {
    given: Vec<(&'static str, String)>,
    /// The command as it was called.
    called: String,
    command: &'static Command,
    sections: &'static [Section],
}

impl Args {
    fn read(
        sections: &'static [Section],
        section: &Section,
        command: &'static Command,
        words: impl Iterator<Item = String>,
    ) -> Result<Args, String> {
        let called = format!("{} {}", section.name, command.name).trim_start().to_string();
        let mut out = Args { given: Vec::new(), called, command, sections };
        let (mut words, mut places) = (words.peekable(), command.words.iter());
        while let Some(word) = words.next() {
            if !word.starts_with("--") {
                let last = || command.words.last().filter(|word| word.ends_with("..."));
                let place = places.next().or_else(last).ok_or_else(|| format!("{}: unexpected '{word}'", out.called))?;
                out.given.push((place, word));
                continue;
            }
            let (name, joined) = match word.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (word.as_str(), None),
            };
            if let Some(switch) = command.switches.iter().find(|&&switch| switch == word) {
                out.given.push((switch, String::new()));
            } else if let Some((option, _)) = command.options.iter().find(|option| option.0 == name) {
                // The name of the next option is no value, unless it is written as --name=value.
                let value = joined.or_else(|| words.next_if(|word| !word.starts_with("--")));
                let value = value.ok_or_else(|| format!("{name} needs a value"))?;
                out.given.push((option, value));
            } else {
                return Err(format!("{}: unknown option {name}", out.called));
            }
        }
        Ok(out)
    }

    /// Have a section draw its marks anew; none where they do not follow from what the folder holds.
    pub fn draw_marks(&self, name: &str) -> Result<Option<Vec<String>>, String> {
        let marks = self.sections.iter().find(|section| section.name == name).and_then(|section| section.marks);
        marks.map(|marks| marks(self.need(WORK.0)?)).transpose()
    }

    pub fn has(&self, name: &str) -> bool {
        self.given.iter().any(|given| given.0 == name)
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        let default = self.command.options.iter().find(|option| option.0 == name && !option.1.is_empty());
        let given = self.given.iter().rfind(|given| given.0 == name).map(|given| given.1.as_str());
        given.or(default.map(|option| option.1))
    }

    /// Every word that was given for a place that takes several.
    pub fn all(&self, name: &str) -> Vec<&str> {
        self.given.iter().filter(|given| given.0 == name).map(|given| given.1.as_str()).collect()
    }

    pub fn need(&self, name: &str) -> Result<&str, String> {
        self.get(name).filter(|text| !text.is_empty()).ok_or_else(|| format!("{} needs {name}", self.called))
    }

    pub fn number<T: std::str::FromStr>(&self, name: &str) -> Result<T, String> {
        let text = self.need(name)?;
        text.parse().map_err(|_| format!("{name} needs a number, not '{text}'"))
    }

    /// Finite numbers, with commas between them where there is more than one.
    pub fn reals<const N: usize>(&self, name: &str) -> Result<[f64; N], String> {
        let text = self.need(name)?;
        let one = |part: &str| part.trim().parse().ok().filter(|x: &f64| x.is_finite());
        let found: Option<Vec<f64>> = text.split(',').map(one).collect();
        found.and_then(|found| found.try_into().ok()).ok_or_else(|| match N {
            1 => format!("{name} needs a number, not '{text}'"),
            _ => format!("{name} needs {N} numbers with commas between them, not '{text}'"),
        })
    }

    pub fn one_of(&self, name: &str, allowed: &[&str]) -> Result<&str, String> {
        let text = self.need(name)?;
        match allowed.contains(&text) {
            true => Ok(text),
            false => Err(format!("{name} is one of {}, not '{text}'", allowed.join(", "))),
        }
    }
}
