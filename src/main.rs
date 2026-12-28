mod action;
mod audio;
mod hotkey;
mod inject;

use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use action::{Action, ActionRunner};
use audio::{Endpoint, Flow};
use hotkey::{HotkeyDef, HotkeyGesture, HotkeyMode, HotkeyState};

const VERSION: &str = env!("CARGO_PKG_VERSION");

const USAGE: &str = r#"micswitchlite — lightweight microphone switch (MVP)

USAGE:
    micswitchlite list [input|output]
    micswitchlite state [input|output] [--device <id|name>]
    micswitchlite mute [input|output] [--device <id|name>]
    micswitchlite unmute [input|output] [--device <id|name>]
    micswitchlite toggle [input|output] [--device <id|name>]
    micswitchlite volume <0-100> [input|output] [--device <id|name>]

    micswitchlite listen --hotkey <gesture> [--hotkey <gesture>...]
                         [--action <name>] [--no-suppress] [--ignore-modifiers]
                         [--once] [--max-seconds <N>]
    micswitchlite inject --key <gesture> [--hold-ms <ms>]

    micswitchlite --version | --help

Default flow is "input" (microphone). Without --device the default console
device of that flow is used. <id|name> matches an endpoint id exactly or a
case-insensitive substring of its friendly name.

listen installs global low-level keyboard/mouse hooks and runs the given
action when one of the hotkeys fires. Hotkey gestures look like `Ctrl+Shift+M`,
`Alt+XButton1`, `F11`, `MediaPlayPause`. Actions: mic-toggle (default),
mic-mute, mic-unmute, mic-ptt, mic-ptm, out-toggle, out-mute, out-unmute,
out-vol-up, out-vol-down. Hotkeys are suppressed by default (`--no-suppress`
disables that). `inject` sends synthetic input, useful to test `listen`.
"#;

#[derive(Debug, PartialEq)]
enum Cmd {
    List,
    State,
    Mute,
    Unmute,
    Toggle,
    Volume(u8),
    Listen {
        gestures: Vec<String>,
        action: String,
        suppress: bool,
        ignore_modifiers: bool,
        max_seconds: Option<u64>,
        once: bool,
    },
    Inject {
        gesture: String,
        hold_ms: u64,
    },
    Help,
    Version,
}

#[derive(Debug, PartialEq)]
struct Args {
    cmd: Cmd,
    flow: Flow,
    device: Option<String>,
}

#[derive(Debug, PartialEq)]
enum Kind {
    List,
    State,
    Mute,
    Unmute,
    Toggle,
    Volume,
    Listen,
    Inject,
    Help,
    Version,
}

fn parse(argv: &[String]) -> Result<Args, String> {
    let mut kind: Option<Kind> = None;
    let mut flow: Option<Flow> = None;
    let mut device: Option<String> = None;
    let mut volume: Option<u8> = None;
    let mut gestures: Vec<String> = Vec::new();
    let mut action = String::from("mic-toggle");
    let mut suppress = true;
    let mut ignore_modifiers = false;
    let mut max_seconds: Option<u64> = None;
    let mut once = false;
    let mut inject_key: Option<String> = None;
    let mut hold_ms: u64 = 100;

    let mut i = 0;
    while i < argv.len() {
        let a = argv[i].as_str();
        match a {
            "--help" | "-h" | "help" => kind = Some(Kind::Help),
            "--version" | "-V" => kind = Some(Kind::Version),
            "input" | "in" | "--input" => {
                if flow.replace(Flow::Input).is_some() {
                    return Err("flow specified twice".into());
                }
            }
            "output" | "out" | "--output" => {
                if flow.replace(Flow::Output).is_some() {
                    return Err("flow specified twice".into());
                }
            }
            "--device" | "-d" => {
                i += 1;
                let value = argv.get(i).ok_or("--device requires a value")?;
                device = Some(value.clone());
            }
            "--hotkey" => {
                i += 1;
                let value = argv.get(i).ok_or("--hotkey requires a gesture")?;
                gestures.push(value.clone());
            }
            "--action" => {
                i += 1;
                let value = argv.get(i).ok_or("--action requires a value")?;
                action = value.clone();
            }
            "--suppress" => suppress = true,
            "--no-suppress" => suppress = false,
            "--ignore-modifiers" => ignore_modifiers = true,
            "--once" => once = true,
            "--max-seconds" => {
                i += 1;
                let value = argv.get(i).ok_or("--max-seconds requires a value")?;
                max_seconds = Some(
                    value
                        .parse::<u64>()
                        .map_err(|_| format!("invalid --max-seconds: {value}"))?,
                );
            }
            "--key" => {
                i += 1;
                let value = argv.get(i).ok_or("--key requires a gesture")?;
                inject_key = Some(value.clone());
            }
            "--hold-ms" => {
                i += 1;
                let value = argv.get(i).ok_or("--hold-ms requires a value")?;
                hold_ms = value
                    .parse::<u64>()
                    .map_err(|_| format!("invalid --hold-ms: {value}"))?;
            }
            other => {
                if let Some(value) = other.strip_prefix("--device=") {
                    device = Some(value.to_string());
                } else if let Some(value) = other.strip_prefix("--hotkey=") {
                    gestures.push(value.to_string());
                } else if kind.is_none() {
                    match other {
                        "list" | "ls" => kind = Some(Kind::List),
                        "state" | "status" => kind = Some(Kind::State),
                        "mute" => kind = Some(Kind::Mute),
                        "unmute" => kind = Some(Kind::Unmute),
                        "toggle" => kind = Some(Kind::Toggle),
                        "listen" | "daemon" => kind = Some(Kind::Listen),
                        "inject" => kind = Some(Kind::Inject),
                        "volume" | "vol" => {
                            i += 1;
                            let raw = argv.get(i).ok_or("volume requires a value 0-100")?;
                            let value: i32 = raw
                                .parse()
                                .map_err(|_| format!("invalid volume value: {raw}"))?;
                            if !(0..=100).contains(&value) {
                                return Err(format!("volume out of range 0-100: {value}"));
                            }
                            volume = Some(value as u8);
                            kind = Some(Kind::Volume);
                        }
                        other => return Err(format!("unknown command: {other}")),
                    }
                } else {
                    return Err(format!("unexpected argument: {other}"));
                }
            }
        }
        i += 1;
    }

    let kind = kind.ok_or("no command given; try --help")?;
    let cmd = match kind {
        Kind::Help => Cmd::Help,
        Kind::Version => Cmd::Version,
        Kind::List => Cmd::List,
        Kind::State => Cmd::State,
        Kind::Mute => Cmd::Mute,
        Kind::Unmute => Cmd::Unmute,
        Kind::Toggle => Cmd::Toggle,
        Kind::Volume => Cmd::Volume(volume.ok_or("volume requires a value 0-100")?),
        Kind::Listen => {
            if gestures.is_empty() {
                return Err("listen requires at least one --hotkey <gesture>".into());
            }
            for gesture in &gestures {
                HotkeyGesture::parse(gesture)?;
            }
            if Action::parse(&action).is_none() {
                return Err(format!(
                    "unknown action: `{action}` (try mic-toggle, mic-ptt, out-vol-up, ...)"
                ));
            }
            Cmd::Listen {
                gestures,
                action,
                suppress,
                ignore_modifiers,
                max_seconds,
                once,
            }
        }
        Kind::Inject => {
            let gesture = inject_key.ok_or("inject requires --key <gesture>")?;
            HotkeyGesture::parse(&gesture)?;
            Cmd::Inject { gesture, hold_ms }
        }
    };
    Ok(Args {
        cmd,
        flow: flow.unwrap_or(Flow::Input),
        device,
    })
}

fn format_endpoint(ep: &Endpoint) -> String {
    let marker = if ep.is_default { '*' } else { ' ' };
    format!("{marker} {}\n      id: {}", ep.describe(), ep.id)
}

fn run(args: Args) -> Result<(), String> {
    match args.cmd {
        Cmd::Help => {
            println!("{USAGE}");
            Ok(())
        }
        Cmd::Version => {
            println!("micswitchlite {VERSION}");
            Ok(())
        }
        Cmd::List => {
            let eps = audio::list(args.flow)?;
            if eps.is_empty() {
                println!("no active {} endpoints", args.flow.label());
            }
            for ep in &eps {
                println!("{}", format_endpoint(ep));
            }
            Ok(())
        }
        Cmd::State => {
            let ep = audio::state(args.flow, args.device.as_deref())?;
            println!("{}", format_endpoint(&ep));
            Ok(())
        }
        Cmd::Mute => {
            let ep = audio::set_mute(args.flow, args.device.as_deref(), true)?;
            println!("{}", format_endpoint(&ep));
            Ok(())
        }
        Cmd::Unmute => {
            let ep = audio::set_mute(args.flow, args.device.as_deref(), false)?;
            println!("{}", format_endpoint(&ep));
            Ok(())
        }
        Cmd::Toggle => {
            let ep = audio::toggle_mute(args.flow, args.device.as_deref())?;
            println!("{}", format_endpoint(&ep));
            Ok(())
        }
        Cmd::Volume(v) => {
            let ep = audio::set_volume(args.flow, args.device.as_deref(), v as f32 / 100.0)?;
            println!("{}", format_endpoint(&ep));
            Ok(())
        }
        Cmd::Listen {
            gestures,
            action,
            suppress,
            ignore_modifiers,
            max_seconds,
            once,
        } => run_listen(
            &gestures,
            &action,
            suppress,
            ignore_modifiers,
            max_seconds,
            once,
        ),
        Cmd::Inject { gesture, hold_ms } => {
            let gesture = HotkeyGesture::parse(&gesture)?;
            inject::send(gesture, hold_ms)?;
            println!("injected {gesture} (hold {hold_ms} ms)");
            Ok(())
        }
    }
}

fn run_listen(
    gestures: &[String],
    action_name: &str,
    suppress: bool,
    ignore_modifiers: bool,
    max_seconds: Option<u64>,
    once: bool,
) -> Result<(), String> {
    let action =
        Action::parse(action_name).ok_or_else(|| format!("unknown action: {action_name}"))?;
    let mode = if action.is_hold() {
        HotkeyMode::Hold
    } else {
        HotkeyMode::Click
    };
    let mut defs = Vec::new();
    let mut labels: Vec<(u32, String)> = Vec::new();
    for (index, text) in gestures.iter().enumerate() {
        let gesture = HotkeyGesture::parse(text)?;
        let id = index as u32;
        labels.push((id, gesture.to_string()));
        defs.push(HotkeyDef {
            id,
            gesture,
            mode,
            suppress,
            ignore_modifiers,
        });
    }

    let (mut handle, events) = hotkey::start(defs)?;
    let names = labels
        .iter()
        .map(|(_, g)| g.as_str())
        .collect::<Vec<_>>()
        .join(" / ");
    println!(
        "listening: {names} -> {} ({:?}, suppress={}, ignore_modifiers={})",
        action.name(),
        mode,
        suppress,
        ignore_modifiers
    );

    let mut runner = ActionRunner::new(action);
    let deadline = max_seconds.map(|s| Instant::now() + Duration::from_secs(s));
    loop {
        let event = match deadline {
            Some(deadline) => {
                let now = Instant::now();
                if now >= deadline {
                    break;
                }
                match events.recv_timeout(deadline - now) {
                    Ok(event) => event,
                    Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            None => match events.recv() {
                Ok(event) => event,
                Err(_) => break,
            },
        };
        let pressed = event.state == HotkeyState::Pressed;
        let label = labels
            .iter()
            .find(|(id, _)| *id == event.id)
            .map(|(_, g)| g.as_str())
            .unwrap_or("?");
        let state = match event.state {
            HotkeyState::Pressed => "Pressed",
            HotkeyState::Released => "Released",
        };
        println!("hotkey {label}: {state}");
        if let Some(result) = runner.edge(pressed) {
            match result {
                Ok(line) => println!("  {line}"),
                Err(e) => println!("  error: {e}"),
            }
        }
        if once && pressed {
            break;
        }
    }
    handle.stop();
    Ok(())
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let args = match parse(&argv) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}\n\n{USAGE}");
            std::process::exit(2);
        }
    };
    if let Err(e) = run(args) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn empty_args_is_error() {
        assert!(parse(&[]).is_err());
    }

    #[test]
    fn mute_defaults_to_input_flow_and_default_device() {
        let a = parse(&v(&["mute"])).unwrap();
        assert_eq!(a.cmd, Cmd::Mute);
        assert_eq!(a.flow, Flow::Input);
        assert_eq!(a.device, None);
    }

    #[test]
    fn flow_and_device_flags_any_order() {
        let a = parse(&v(&["toggle", "--output", "--device", "Speakers"])).unwrap();
        assert_eq!(a.cmd, Cmd::Toggle);
        assert_eq!(a.flow, Flow::Output);
        assert_eq!(a.device.as_deref(), Some("Speakers"));

        let a = parse(&v(&["--device=Headset", "unmute", "input"])).unwrap();
        assert_eq!(a.cmd, Cmd::Unmute);
        assert_eq!(a.flow, Flow::Input);
        assert_eq!(a.device.as_deref(), Some("Headset"));
    }

    #[test]
    fn volume_parses_and_validates_range() {
        assert_eq!(parse(&v(&["volume", "42"])).unwrap().cmd, Cmd::Volume(42));
        assert_eq!(
            parse(&v(&["vol", "0", "output"])).unwrap().cmd,
            Cmd::Volume(0)
        );
        assert!(parse(&v(&["volume", "101"])).is_err());
        assert!(parse(&v(&["volume", "-1"])).is_err());
        assert!(parse(&v(&["volume", "abc"])).is_err());
        assert!(parse(&v(&["volume"])).is_err());
    }

    #[test]
    fn help_and_version_ignore_rest() {
        assert_eq!(parse(&v(&["--help"])).unwrap().cmd, Cmd::Help);
        assert_eq!(parse(&v(&["--version"])).unwrap().cmd, Cmd::Version);
    }

    #[test]
    fn rejects_duplicates_and_unknown() {
        assert!(parse(&v(&["list", "input", "output"])).is_err());
        assert!(parse(&v(&["frobnicate"])).is_err());
        assert!(parse(&v(&["mute", "--device"])).is_err());
        assert!(parse(&v(&["list", "extra"])).is_err());
    }

    #[test]
    fn listen_parses_repeated_hotkeys_and_flags() {
        let a = parse(&v(&[
            "listen",
            "--hotkey",
            "Ctrl+Shift+M",
            "--hotkey=Alt+M",
            "--action",
            "mic-ptt",
            "--no-suppress",
            "--ignore-modifiers",
            "--once",
            "--max-seconds",
            "5",
        ]))
        .unwrap();
        match a.cmd {
            Cmd::Listen {
                gestures,
                action,
                suppress,
                ignore_modifiers,
                max_seconds,
                once,
            } => {
                assert_eq!(gestures, v(&["Ctrl+Shift+M", "Alt+M"]));
                assert_eq!(action, "mic-ptt");
                assert!(!suppress);
                assert!(ignore_modifiers);
                assert_eq!(max_seconds, Some(5));
                assert!(once);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn listen_defaults_and_validation() {
        let a = parse(&v(&["listen", "--hotkey", "F9"])).unwrap();
        match a.cmd {
            Cmd::Listen {
                action,
                suppress,
                ignore_modifiers,
                max_seconds,
                once,
                ..
            } => {
                assert_eq!(action, "mic-toggle");
                assert!(suppress);
                assert!(!ignore_modifiers);
                assert_eq!(max_seconds, None);
                assert!(!once);
            }
            other => panic!("unexpected command: {other:?}"),
        }
        assert!(parse(&v(&["listen"])).is_err());
        assert!(parse(&v(&["listen", "--hotkey", "Bogus+Key"])).is_err());
        assert!(parse(&v(&["listen", "--hotkey", "F9", "--action", "nope"])).is_err());
        assert!(parse(&v(&["listen", "--hotkey", "F9", "--max-seconds", "x"])).is_err());
    }

    #[test]
    fn inject_parses_key_and_hold() {
        let a = parse(&v(&["inject", "--key", "Ctrl+Shift+M", "--hold-ms", "250"])).unwrap();
        assert_eq!(
            a.cmd,
            Cmd::Inject {
                gesture: "Ctrl+Shift+M".into(),
                hold_ms: 250
            }
        );
        let a = parse(&v(&["inject", "--key", "XButton1"])).unwrap();
        assert_eq!(
            a.cmd,
            Cmd::Inject {
                gesture: "XButton1".into(),
                hold_ms: 100
            }
        );
        assert!(parse(&v(&["inject"])).is_err());
        assert!(parse(&v(&["inject", "--key", "Nope"])).is_err());
        assert!(parse(&v(&["inject", "--key", "F9", "--hold-ms", "x"])).is_err());
    }
}
