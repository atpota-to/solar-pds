//! What of the usage is shown to somebody who asks for it, or who gave a command what it does
//! not take: the lines of that one command, and what is wrong with its flags.

use crate::USAGE;

/// The words that ask for the usage in place of a command.
const HELP: [&str; 3] = ["help", "--help", "-h"];

/// The ways to give the command that these words begin with. None if there is no such command.
fn forms(args: &[String]) -> Vec<&'static str> {
    let word = |form: &str, at: usize| {
        let given = args.get(at).map(String::as_str);
        given.is_some_and(|given| form.split_whitespace().nth(at) == Some(given))
    };
    let mut forms: Vec<&str> = USAGE.split("\n  solarpds ").skip(1).collect();
    forms.retain(|form| word(form, 0));
    // `plc` and some others have commands of their own.
    if forms.iter().any(|form| word(form, 1)) {
        forms.retain(|form| word(form, 1));
    }
    forms
}

/// The usage of these alone.
fn lines(forms: &[&str]) -> String {
    forms.iter().fold("usage:".to_owned(), |mut all, form| {
        all.push_str("\n  solarpds ");
        all.push_str(form);
        all
    })
}

/// What these words are to be answered with if they ask for the usage and for nothing else.
pub fn asked(args: &[String]) -> Option<String> {
    let is_help = |word: &String| HELP.contains(&word.as_str());
    let of = match args {
        [help] if is_help(help) => return Some(USAGE.to_owned()),
        [help, of @ ..] if is_help(help) => of,
        [_, help] if is_help(help) => args,
        // The second word is one of the command's own.
        [_, second, help]
            if is_help(help)
                && forms(args)
                    .iter()
                    .all(|form| form.split_whitespace().nth(1) == Some(second.as_str())) =>
        {
            args
        }
        [.., last] if last == "--help" => args,
        _ => return None,
    };
    let forms = forms(of);
    (!forms.is_empty()).then(|| lines(&forms))
}

/// The first flag that has to be given with a command of this form and was not: outside of all
/// brackets there is what has to be there.
fn lacks<'a>(form: &'a str, args: &[String]) -> Option<&'a str> {
    let mut depth = 0;
    form.split_whitespace().find(|word| {
        let is_outside = depth == 0;
        depth += word.matches('[').count();
        depth -= word.matches(']').count().min(depth);
        is_outside && word.starts_with("--") && !args.iter().any(|arg| arg == word)
    })
}

/// What somebody is told whose command did not understand these words: the flag that it does
/// not have, or the first that it needs, or else those that were given, and how the command is
/// given.
pub fn misused(args: &[String]) -> String {
    let args = match args {
        [help, of @ ..] if !of.is_empty() && HELP.contains(&help.as_str()) => of,
        _ => args,
    };
    let forms = forms(args);
    let Some(first) = forms.first() else {
        return match args.first() {
            Some(word) => format!("there is no command {word}: `solarpds help` names all of them"),
            None => USAGE.to_owned(),
        };
    };
    let is_flag = |word: &&str| word.starts_with("--");
    let ends = |c: char| c.is_whitespace() || "[]|.".contains(c);
    let has = |form: &str, flag: &str| form.split(ends).any(|word| word == flag);
    let flags = args.iter().map(String::as_str).filter(is_flag);
    let given: Vec<&str> = flags.collect();
    let is_unknown = |flag: &&&str| !forms.iter().any(|form| has(form, flag));
    let what = if let Some(flag) = given.iter().find(is_unknown) {
        format!("there is no {flag} here\n")
    } else if let (Some(flag), true) = (
        lacks(first, args),
        forms.iter().all(|form| lacks(form, args).is_some()),
    ) {
        format!("{flag} is missing\n")
    } else if given.is_empty() {
        String::new()
    } else {
        let given = given.join(" ");
        format!("something is missing, or does not go together with {given}\n")
    };
    what + &lines(&forms)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The words of a line.
    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn a_flag_that_a_command_does_not_have_or_lacks_is_named_above_its_own_lines() {
        for (line, first, second) in [
            (
                "move-in s --tokn x",
                "there is no --tokn here",
                "move-in <store>",
            ),
            (
                "let-in s did:plc:x",
                "--hostname is missing",
                "let-in <store>",
            ),
            (
                "move-out s d --to u",
                "--password is missing",
                "move-out <store>",
            ),
            (
                "plc change s --new-key",
                "there is no --new-key here",
                "plc change <store>",
            ),
            ("recover s d", "--hostname is missing", "recover <store>"),
        ] {
            let said = misused(&words(line));
            let mut lines = said.lines();
            assert_eq!(lines.next(), Some(first), "{line}");
            assert_eq!(lines.next(), Some("usage:"), "{line}");
            assert!(lines.next().unwrap().contains(second), "{line}: {said}");
            let command = second.split(" <").next().unwrap();
            let others = said.lines().filter(|line| line.starts_with("  solarpds "));
            for other in others {
                assert!(other.contains(command), "{line}: {other}");
            }
        }
        // Each of these is a flag of the command, and it is not taken like that.
        for (line, given) in [
            ("move-out s d --close --to u", "--close --to"),
            (
                "recover s d --hostname h --repo x --empty-repo",
                "--hostname --repo --empty-repo",
            ),
            ("plc change s d --send", "--send"),
        ] {
            let said = misused(&words(line));
            let words = format!("something is missing, or does not go together with {given}\n");
            assert!(said.starts_with(&words), "{line}: {said}");
        }
        // Where it is something else than a flag, the lines say how it is.
        for line in [
            "accounts",
            "app-password s d make it",
            "plc",
            "create-account s",
        ] {
            assert!(
                misused(&words(line)).starts_with("usage:\n  solarpds "),
                "{line}"
            );
        }
        assert_eq!(misused(&[]), USAGE);
        assert!(misused(&words("frob it")).starts_with("there is no command frob"));
    }

    #[test]
    fn help_is_all_of_it_or_that_of_one_command() {
        for line in ["help", "--help", "-h"] {
            assert_eq!(asked(&words(line)).unwrap(), USAGE, "{line}");
        }
        for line in [
            "help let-in",
            "let-in --help",
            "let-in -h",
            "let-in s d --help",
        ] {
            let said = asked(&words(line)).unwrap();
            assert!(
                said.starts_with("usage:\n  solarpds let-in <store>"),
                "{line}"
            );
            assert!(said.len() < 600, "{line}: {said}");
        }
        assert_eq!(asked(&words("accounts s")), None);
        for line in ["plc change -h", "help plc change", "plc change s d --help"] {
            let said = asked(&words(line)).unwrap();
            assert!(said.starts_with("usage:\n  solarpds plc change"), "{line}");
        }
        for line in ["help frob", "frob --help", "frob it -h"] {
            assert_eq!(asked(&words(line)), None, "{line}");
            let said = misused(&words(line));
            assert!(said.starts_with("there is no command frob"), "{said}");
        }
        // A record key can be called so, and a file.
        assert_eq!(asked(&words("write s d delete a.b.c -h")), None);
    }

    /// Every command that the program knows has its lines, and every flag of them is one that
    /// is found in there.
    #[test]
    fn every_line_of_the_usage_is_found_by_its_command() {
        for form in USAGE.split("\n  solarpds ").skip(1) {
            let first = form.split_whitespace().next().unwrap();
            assert!(!forms(&words(first)).is_empty(), "{first}");
        }
    }
}
