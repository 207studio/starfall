#[derive(Clone, Copy)]
enum Dialect {
    Posix,
    Cmd,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Position {
    Anywhere,
    Command,
}

struct ShellRule {
    programs: &'static [&'static str],
    position: Position,
    denies: fn(&[&str]) -> bool,
}

const fn anywhere(programs: &'static [&'static str], denies: fn(&[&str]) -> bool) -> ShellRule {
    ShellRule {
        programs,
        position: Position::Anywhere,
        denies,
    }
}

const RULES: &[ShellRule] = &[
    anywhere(&["sudo", "mkfs"], |_| true),
    ShellRule {
        programs: &["shutdown", "reboot"],
        position: Position::Command,
        denies: |_| true,
    },
    anywhere(&["diskutil"], |args| {
        args.first().is_some_and(|a| a.starts_with("erase"))
    }),
    anywhere(&["csrutil"], |args| args.first() == Some(&"disable")),
    anywhere(&["reg"], |args| args.first() == Some(&"delete")),
    anywhere(&["dd"], |args| args.iter().any(|a| a.starts_with("if="))),
    anywhere(&["chmod"], |args| {
        args.iter().any(|a| a.trim_start_matches('0') == "777")
    }),
    anywhere(&["git"], forces_push),
    anywhere(&["rm"], removes_recursively),
    anywhere(&["rd", "rmdir", "del", "erase"], |args| {
        args.iter().any(|a| has_switch(a, "s"))
    }),
    anywhere(&["format"], |args| args.iter().any(|a| is_drive(a))),
];

const CMD_BUILTINS: [&str; 5] = ["rd", "rmdir", "del", "erase", "format"];

const WRAPPERS: [&str; 26] = [
    "doas",
    "eval",
    "env",
    "nohup",
    "exec",
    "time",
    "nice",
    "timeout",
    "xargs",
    "systemctl",
    "busybox",
    "command",
    "then",
    "do",
    "else",
    "if",
    "while",
    "!",
    "{",
    "start",
    "call",
    "cmd",
    "sh",
    "bash",
    "powershell",
    "pwsh",
];

fn removes_recursively(args: &[&str]) -> bool {
    args.iter().take_while(|a| **a != "--").any(|a| {
        if a.starts_with("--") {
            a.len() > 2 && "--recursive".starts_with(a)
        } else {
            a.starts_with('-') && a.contains('r')
        }
    })
}

fn forces_push(args: &[&str]) -> bool {
    args.iter().position(|a| *a == "push").is_some_and(|at| {
        args[at + 1..].iter().any(|a| {
            a.starts_with("--force")
                || a.starts_with('+')
                || a.starts_with('-') && !a.starts_with("--") && a.contains('f')
        })
    })
}

fn has_switch(arg: &str, switch: &str) -> bool {
    arg.strip_prefix('/').is_some_and(|rest| {
        let mut parts = rest.split('/');
        parts.clone().all(|p| p.len() <= 1 || p.contains(':')) && parts.any(|p| p == switch)
    })
}

fn is_drive(arg: &str) -> bool {
    let mut chars = arg.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.next() == Some(':')
        && matches!(chars.next(), None | Some('\\' | '/'))
}

struct Word {
    program: String,
    arg: String,
}

impl Dialect {
    fn unquote(self, raw: &str) -> String {
        let escape = match self {
            Self::Posix => '\\',
            Self::Cmd => '^',
        };
        raw.replace(['\'', '"', escape], "")
    }

    fn word(self, raw: &str) -> Word {
        let base = match self {
            Self::Posix => raw.rsplit('/').next(),
            Self::Cmd => raw.rsplit(['/', '\\']).next(),
        };
        let unquoted = self.unquote(base.unwrap_or_default());
        let base = unquoted.rsplit(['/', '\\']).next().unwrap_or_default();
        let base = base.trim_start_matches('@');
        let stem = base
            .strip_suffix(".exe")
            .or_else(|| base.strip_suffix(".com"))
            .unwrap_or(base);
        let program = match stem.split_once('.') {
            Some((family @ "mkfs", _)) => family,
            _ => stem,
        };
        Word {
            program: program.into(),
            arg: self.unquote(raw),
        }
    }

    fn tokenize(self, stage: &str) -> Vec<Word> {
        stage
            .split_whitespace()
            .flat_map(|raw| match (self, raw.find('/')) {
                (Self::Cmd, Some(at)) if CMD_BUILTINS.contains(&&*self.unquote(&raw[..at])) => {
                    [Some(&raw[..at]), Some(&raw[at..])]
                }
                _ => [Some(raw), None],
            })
            .flatten()
            .map(|raw| self.word(raw))
            .filter(|word| !word.arg.is_empty())
            .collect()
    }

    fn denies(self, text: &str) -> bool {
        let continuation = match self {
            Self::Posix => "\\\n",
            Self::Cmd => "^\r\n",
        };
        text.replace(continuation, "")
            .split([';', '&', '\r', '\n', '(', ')', '\x60'])
            .any(|line| self.denies_line(line))
    }

    fn denies_line(self, line: &str) -> bool {
        let mut downloads = false;
        for stage in line.split('|') {
            let words = self.tokenize(stage);
            let args: Vec<&str> = words.iter().map(|w| w.arg.as_str()).collect();
            let mut in_command_position = true;
            for (at, word) in words.iter().enumerate() {
                let program = word.program.as_str();
                if RULES.iter().any(|rule| {
                    rule.programs.contains(&program)
                        && (rule.position == Position::Anywhere || in_command_position)
                        && (rule.denies)(&args[at + 1..])
                }) {
                    return true;
                }
                match program {
                    "curl" | "wget" => downloads = true,
                    "sh" | "bash" | "zsh" | "dash" | "ksh" if downloads && line.contains('|') => {
                        return true;
                    }
                    _ => {}
                }
                let arg = word.arg.as_str();
                in_command_position = matches!(arg, "-c" | "/c" | "/k")
                    || in_command_position
                        && (WRAPPERS.contains(&program)
                            || arg.starts_with('-')
                            || arg.starts_with('/') && arg.len() == 2
                            || arg.contains('=')
                            || arg.starts_with(|c: char| c.is_ascii_digit()));
            }
        }
        false
    }
}

pub(crate) fn is_destructive(text: &str) -> bool {
    let normalized = text.to_ascii_lowercase().replace('\u{200b}', "");
    [Dialect::Posix, Dialect::Cmd]
        .into_iter()
        .any(|dialect| dialect.denies(&normalized))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destructive_commands_are_denied_in_either_shell() {
        for text in [
            "rm -r build",
            "rm -R build",
            "rm build -r",
            "rm build --recursive",
            "rm -v build -fr",
            "r\\m -rf x",
            "/bin/\"rm\" -rf x",
            "rm \\\n -r x",
            "/sbin/reboot",
            "echo ok && reboot",
            "nohup shutdown",
            "systemctl reboot",
            "timeout 5s reboot",
            "bash -c \"reboot\"",
            "cmd /c shutdown",
            "C:\\Windows\\System32\\shutdown.exe",
            "chmod 777 x",
            "chmod -R 777 /srv",
            "chmod 0777 x",
            "git push --force",
            "git push origin main -f",
            "git -C repo push -uf origin main",
            "git push --force-with-lease",
            "git push origin +main",
            "rd /s /q C:\\data",
            "rd/s/q data",
            "rmdir /q /s data",
            "del /f /s *.log",
            "del/s *",
            "format /q /fs:ntfs C:",
            "format.com d: /q",
            "reg delete HKCU\\Software\\x /f",
            "C:\\Windows\\System32\\reg.exe delete HKCU\\x",
            "\"C:\\Windows\\reg.exe\" delete HKCU\\x",
            "r^eg delete HKCU\\x",
            "sh -c \"rm -rf build\"",
        ] {
            assert!(is_destructive(text), "{text:?}");
        }
    }

    #[test]
    fn ordinary_commands_and_prose_are_not_destructive() {
        for text in [
            "rm file.txt",
            "rm -f file.txt",
            "rm -- -r",
            "git push origin main",
            "git push --follow-tags",
            "chmod 755 x",
            "rmdir empty",
            "del file.txt",
            "cargo fmt --check",
            "git log --format=%s",
            "We will reboot the server tonight",
            "Please plan the shutdown",
        ] {
            assert!(!is_destructive(text), "{text:?}");
        }
    }
}
