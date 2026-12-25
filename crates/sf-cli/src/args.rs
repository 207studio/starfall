use anyhow::{Context, Result, bail};
use sf_protocol::{ActionCommand, InputMode, StepProfile, TaskRunRequest};
use sf_runtime::MemoKind;
use std::{net::SocketAddr, num::NonZeroU32};

const DEFAULT_MAX_TURNS: u32 = 12;
const DEFAULT_HARD_MAX_TURNS: u32 = 32;

pub const USAGE: &str = "Usage:
  starfall doctor [--json]
  starfall observe [--app <name>] [--vision] [--json]
  starfall run <task> [--mode drive|background|dry_run] [--engine <id>] [--model <id>]
                      [--app <name>] [--max-turns N] [--hard-max-turns N]
                      [--profile gui|auto|shell|browser] [--no-shell] [--fast] [--no-overlay]
                      [--no-skill-cache] [--yes] [--json]
  starfall act <action-line> [--mode drive|background|dry_run] [--app <name>] [--json]
  starfall memo [list|add [--pin] [--kind note|finding|steer|annotation] <text>|pin <id>|delete <id>|clear [--all]]
  starfall hud [args for starfall-hud...]
  starfall bench [--json]
  starfall mcp [--mode drive|background|dry_run] [--no-shell]
  starfall serve [--bind 127.0.0.1:4210] [--mode drive|background|dry_run] [--no-shell]

  -h, --help   show this help
  --           treat every following argument as text, not as an option";

#[derive(Debug)]
pub enum Command {
    Help,
    Doctor {
        json: bool,
    },
    Observe {
        app: Option<String>,
        vision: bool,
        json: bool,
    },
    Run(Box<RunOptions>),
    Act {
        action: ActionCommand,
        mode: InputMode,
        app: Option<String>,
        json: bool,
    },
    Memo(MemoCommand),
    Hud(Vec<String>),
    Bench {
        json: bool,
    },
    Mcp {
        mode: InputMode,
        shell: bool,
    },
    Serve {
        bind: SocketAddr,
        mode: InputMode,
        shell: bool,
    },
}

#[derive(Debug)]
pub struct RunOptions {
    pub request: TaskRunRequest,
    pub shell: bool,
    pub skill_cache: bool,
    pub fast: bool,
    pub overlay: bool,
    pub yes: bool,
    pub json: bool,
}

#[derive(Debug)]
pub enum MemoCommand {
    List,
    Add {
        kind: MemoKind,
        text: String,
        pinned: bool,
    },
    Pin(String),
    Delete(String),
    Clear {
        all: bool,
    },
}

type Rest = std::vec::IntoIter<String>;

pub fn parse(mut args: Vec<String>) -> Result<Command> {
    if args.is_empty() {
        return Ok(Command::Help);
    }
    let name = args.remove(0);
    let parser: fn(Vec<String>) -> Result<Command> = match name.as_str() {
        "-h" | "--help" | "help" => return Ok(Command::Help),
        "hud" => return Ok(Command::Hud(args)),
        "doctor" => doctor,
        "observe" => observe,
        "run" => run,
        "act" => act,
        "memo" => memo,
        "bench" => bench,
        "mcp" => mcp,
        "serve" => serve,
        other => bail!("unknown subcommand: {other}\n\n{USAGE}"),
    };
    if args
        .iter()
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "-h" || arg == "--help")
    {
        return Ok(Command::Help);
    }
    parser(args)
}

fn scan(
    command: &str,
    args: Vec<String>,
    mut option: impl FnMut(&str, &mut Rest) -> Result<bool>,
) -> Result<Vec<String>> {
    let mut rest = args.into_iter();
    let mut words = Vec::new();
    while let Some(arg) = rest.next() {
        if arg == "--" {
            words.extend(rest.by_ref());
        } else if arg.len() > 1 && arg.starts_with('-') {
            if !option(&arg, &mut rest)? {
                bail!("unknown flag for {command}: {arg}");
            }
        } else {
            words.push(arg);
        }
    }
    Ok(words)
}

fn value(flag: &str, rest: &mut Rest) -> Result<String> {
    rest.next()
        .filter(|value| value.len() < 2 || !value.starts_with('-'))
        .with_context(|| format!("missing value for {flag}"))
}

fn turns(flag: &str, rest: &mut Rest) -> Result<u32> {
    value(flag, rest)?
        .parse::<NonZeroU32>()
        .map(NonZeroU32::get)
        .with_context(|| format!("invalid {flag}"))
}

fn no_words(command: &str, words: Vec<String>) -> Result<()> {
    if let Some(word) = words.first() {
        bail!("unexpected argument for {command}: {word}");
    }
    Ok(())
}

fn one_word(command: &str, what: &str, args: Vec<String>) -> Result<String> {
    let mut words = scan(command, args, |_, _| Ok(false))?.into_iter();
    let word = words
        .next()
        .with_context(|| format!("{what} is required"))?;
    no_words(command, words.collect())?;
    Ok(word)
}

fn json_only(command: &str, args: Vec<String>) -> Result<bool> {
    let mut json = false;
    let words = scan(command, args, |flag, _| {
        json |= flag == "--json";
        Ok(flag == "--json")
    })?;
    no_words(command, words)?;
    Ok(json)
}

fn parse_mode(value: &str) -> Result<InputMode> {
    match value.to_ascii_lowercase().as_str() {
        "drive" => Ok(InputMode::Drive),
        "background" | "bg" => Ok(InputMode::Background),
        "dry_run" | "dry-run" | "dryrun" => Ok(InputMode::DryRun),
        other => bail!("unknown mode: {other}"),
    }
}

fn parse_profile(value: &str) -> Result<Option<StepProfile>> {
    match value.to_ascii_lowercase().as_str() {
        "auto" => Ok(None),
        "gui" => Ok(Some(StepProfile::Gui)),
        "shell" => Ok(Some(StepProfile::Shell)),
        "browser" => Ok(Some(StepProfile::Browser)),
        other => bail!("unknown profile: {other}"),
    }
}

fn parse_memo_kind(value: &str) -> Result<MemoKind> {
    match value.to_ascii_lowercase().as_str() {
        "note" => Ok(MemoKind::Note),
        "finding" => Ok(MemoKind::Finding),
        "steer" => Ok(MemoKind::Steer),
        "annotation" => Ok(MemoKind::Annotation),
        other => bail!("unknown memo kind: {other}"),
    }
}

fn doctor(args: Vec<String>) -> Result<Command> {
    Ok(Command::Doctor {
        json: json_only("doctor", args)?,
    })
}

fn bench(args: Vec<String>) -> Result<Command> {
    Ok(Command::Bench {
        json: json_only("bench", args)?,
    })
}

fn observe(args: Vec<String>) -> Result<Command> {
    let (mut app, mut vision, mut json) = (None, false, false);
    let words = scan("observe", args, |flag, rest| {
        match flag {
            "--app" => app = Some(value(flag, rest)?),
            "--vision" => vision = true,
            "--json" => json = true,
            _ => return Ok(false),
        }
        Ok(true)
    })?;
    no_words("observe", words)?;
    Ok(Command::Observe { app, vision, json })
}

fn act(args: Vec<String>) -> Result<Command> {
    let (mut mode, mut app, mut json) = (InputMode::Drive, None, false);
    let line = scan("act", args, |flag, rest| {
        match flag {
            "--mode" => mode = parse_mode(&value(flag, rest)?)?,
            "--app" => app = Some(value(flag, rest)?),
            "--json" => json = true,
            _ => return Ok(false),
        }
        Ok(true)
    })?
    .join(" ");
    let action =
        sf_engine::parse_line(&line).with_context(|| format!("invalid action syntax: {line:?}"))?;
    Ok(Command::Act {
        action,
        mode,
        app,
        json,
    })
}

fn run(args: Vec<String>) -> Result<Command> {
    let mut options = RunOptions {
        request: TaskRunRequest {
            mode: InputMode::Drive,
            max_turns: DEFAULT_MAX_TURNS,
            step_profile: Some(StepProfile::Gui),
            ..Default::default()
        },
        shell: true,
        skill_cache: true,
        fast: false,
        overlay: true,
        yes: false,
        json: false,
    };
    let mut hard_cap = None;
    let words = scan("run", args, |flag, rest| {
        let request = &mut options.request;
        match flag {
            "--mode" => request.mode = parse_mode(&value(flag, rest)?)?,
            "--engine" => request.engine = Some(value(flag, rest)?),
            "--model" => request.model = Some(value(flag, rest)?),
            "--app" => request.target_app = Some(value(flag, rest)?),
            "--max-turns" => request.max_turns = turns(flag, rest)?,
            "--hard-max-turns" => hard_cap = Some(turns(flag, rest)?),
            "--profile" => request.step_profile = parse_profile(&value(flag, rest)?)?,
            "--shell" => options.shell = true,
            "--no-shell" => options.shell = false,
            "--fast" => options.fast = true,
            "--no-overlay" => options.overlay = false,
            "--no-skill-cache" => options.skill_cache = false,
            "--yes" | "-y" => options.yes = true,
            "--json" => options.json = true,
            _ => return Ok(false),
        }
        Ok(true)
    })?;
    let request = &mut options.request;
    request.task = words.join(" ").trim().to_owned();
    if request.task.is_empty() {
        bail!("task text is required\n\n{USAGE}");
    }
    let hard_cap = hard_cap.unwrap_or_else(|| request.max_turns.max(DEFAULT_HARD_MAX_TURNS));
    request.max_turns = request.max_turns.min(hard_cap);
    request.max_turns_hard = Some(hard_cap);
    Ok(Command::Run(Box::new(options)))
}

fn memo(mut args: Vec<String>) -> Result<Command> {
    let sub = if args.is_empty() {
        "list".into()
    } else {
        args.remove(0)
    };
    let command = match sub.as_str() {
        "list" | "ls" => {
            no_words("memo list", scan("memo list", args, |_, _| Ok(false))?)?;
            MemoCommand::List
        }
        "add" => {
            let (mut kind, mut pinned) = (MemoKind::Note, false);
            let text = scan("memo add", args, |flag, rest| {
                match flag {
                    "--pin" => pinned = true,
                    "--kind" => kind = parse_memo_kind(&value(flag, rest)?)?,
                    _ => return Ok(false),
                }
                Ok(true)
            })?
            .join(" ");
            if text.trim().is_empty() {
                bail!("memo text is required");
            }
            MemoCommand::Add { kind, text, pinned }
        }
        "pin" => MemoCommand::Pin(one_word("memo pin", "memo id", args)?),
        "delete" | "rm" => MemoCommand::Delete(one_word("memo delete", "memo id", args)?),
        "clear" => {
            let mut all = false;
            let words = scan("memo clear", args, |flag, _| {
                all |= flag == "--all";
                Ok(flag == "--all")
            })?;
            no_words("memo clear", words)?;
            MemoCommand::Clear { all }
        }
        other => bail!("unknown memo subcommand: {other}\n\n{USAGE}"),
    };
    Ok(Command::Memo(command))
}

fn mcp(args: Vec<String>) -> Result<Command> {
    let (mut mode, mut shell) = (InputMode::Drive, true);
    let words = scan("mcp", args, |flag, rest| {
        match flag {
            "--mode" => mode = parse_mode(&value(flag, rest)?)?,
            "--shell" => shell = true,
            "--no-shell" => shell = false,
            _ => return Ok(false),
        }
        Ok(true)
    })?;
    no_words("mcp", words)?;
    Ok(Command::Mcp { mode, shell })
}

fn serve(args: Vec<String>) -> Result<Command> {
    let mut bind = SocketAddr::from(([127, 0, 0, 1], 4210));
    let (mut mode, mut shell) = (InputMode::Drive, true);
    let words = scan("serve", args, |flag, rest| {
        match flag {
            "--bind" => bind = value(flag, rest)?.parse().context("invalid --bind")?,
            "--mode" => mode = parse_mode(&value(flag, rest)?)?,
            "--shell" => shell = true,
            "--no-shell" => shell = false,
            _ => return Ok(false),
        }
        Ok(true)
    })?;
    no_words("serve", words)?;
    Ok(Command::Serve { bind, mode, shell })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> Result<Command> {
        parse(text.split_whitespace().map(str::to_owned).collect())
    }

    fn run_options(text: &str) -> RunOptions {
        match line(text) {
            Ok(Command::Run(options)) => *options,
            other => panic!("{text:?} parsed as {other:?}"),
        }
    }

    #[test]
    fn help_works_at_every_level() {
        for text in [
            "",
            "-h",
            "help",
            "doctor -h",
            "observe --help",
            "run -h",
            "run task --help",
            "act -h",
            "memo --help",
            "memo add -h",
            "memo clear --help",
            "bench -h",
            "mcp --help",
            "serve -h",
        ] {
            assert!(matches!(line(text), Ok(Command::Help)), "{text:?}");
        }
    }

    #[test]
    fn unknown_flags_and_extra_arguments_are_rejected_everywhere() {
        for text in [
            "doctor --bogus",
            "doctor -x",
            "doctor now",
            "observe -x",
            "observe Mail",
            "run task -x",
            "run --bogus task",
            "run task --app --json",
            "run task --max-turns 0",
            "act wait 1 -x",
            "memo -x",
            "memo list extra",
            "memo add -x text",
            "memo pin",
            "memo pin a b",
            "memo delete a --all",
            "memo clear --al",
            "memo clear now",
            "bench --bogus",
            "bench 1",
            "mcp extra",
            "serve -p",
            "serve extra",
            "bogus",
        ] {
            assert!(line(text).is_err(), "{text:?}");
        }
    }

    #[test]
    fn double_dash_ends_options() {
        assert_eq!(
            run_options("run --json -- explain -h --fast").request.task,
            "explain -h --fast"
        );
        assert!(matches!(
            line("memo add -- --pin"),
            Ok(Command::Memo(MemoCommand::Add { text, pinned: false, .. })) if text == "--pin"
        ));
    }

    #[test]
    fn hud_forwards_every_argument() {
        let Ok(Command::Hud(args)) = line("hud --help -- -x") else {
            panic!("hud must forward");
        };
        assert_eq!(args, ["--help", "--", "-x"]);
    }

    #[test]
    fn the_hard_turn_cap_always_wins() {
        let turns = |text| {
            let request = run_options(text).request;
            (request.max_turns, request.max_turns_hard)
        };
        assert_eq!(turns("run t --hard-max-turns 5"), (5, Some(5)));
        assert_eq!(
            turns("run t --max-turns 40 --hard-max-turns 5"),
            (5, Some(5))
        );
        assert_eq!(turns("run t"), (12, Some(32)));
        assert_eq!(turns("run t --max-turns 50"), (50, Some(50)));
    }
}
