mod audio;

use audio::{Endpoint, Flow};

const VERSION: &str = env!("CARGO_PKG_VERSION");

const USAGE: &str = r#"micswitchlite — lightweight microphone switch (MVP, Core Audio only)

USAGE:
    micswitchlite list [input|output]
    micswitchlite state [input|output] [--device <id|name>]
    micswitchlite mute [input|output] [--device <id|name>]
    micswitchlite unmute [input|output] [--device <id|name>]
    micswitchlite toggle [input|output] [--device <id|name>]
    micswitchlite volume <0-100> [input|output] [--device <id|name>]
    micswitchlite --version | --help

Default flow is "input" (microphone). Without --device the default console
device of that flow is used. <id|name> matches an endpoint id exactly or a
case-insensitive substring of its friendly name.
"#;

#[derive(Debug, PartialEq)]
enum Cmd {
    List,
    State,
    Mute,
    Unmute,
    Toggle,
    Volume(u8),
    Help,
    Version,
}

#[derive(Debug, PartialEq)]
struct Args {
    cmd: Cmd,
    flow: Flow,
    device: Option<String>,
}

fn parse(argv: &[String]) -> Result<Args, String> {
    let mut cmd: Option<Cmd> = None;
    let mut flow: Option<Flow> = None;
    let mut device: Option<String> = None;
    let mut i = 0;

    while i < argv.len() {
        let a = argv[i].as_str();
        match a {
            "--help" | "-h" | "help" => {
                cmd = Some(Cmd::Help);
            }
            "--version" | "-V" => {
                cmd = Some(Cmd::Version);
            }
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
            other => {
                if let Some(c) = other.strip_prefix("--device=") {
                    device = Some(c.to_string());
                } else if cmd.is_none() {
                    cmd = Some(match other {
                        "list" | "ls" => Cmd::List,
                        "state" | "status" => Cmd::State,
                        "mute" => Cmd::Mute,
                        "unmute" => Cmd::Unmute,
                        "toggle" => Cmd::Toggle,
                        "volume" | "vol" => {
                            i += 1;
                            let raw = argv.get(i).ok_or("volume requires a value 0-100")?;
                            let v: i32 = raw
                                .parse()
                                .map_err(|_| format!("invalid volume value: {raw}"))?;
                            if !(0..=100).contains(&v) {
                                return Err(format!("volume out of range 0-100: {v}"));
                            }
                            Cmd::Volume(v as u8)
                        }
                        other => return Err(format!("unknown command: {other}")),
                    });
                } else {
                    return Err(format!("unexpected argument: {other}"));
                }
            }
        }
        i += 1;
    }

    let cmd = cmd.ok_or("no command given; try --help")?;
    if matches!(cmd, Cmd::Help | Cmd::Version) {
        return Ok(Args {
            cmd,
            flow: flow.unwrap_or(Flow::Input),
            device: None,
        });
    }
    Ok(Args {
        cmd,
        flow: flow.unwrap_or(Flow::Input),
        device,
    })
}

fn format_endpoint(ep: &Endpoint) -> String {
    let marker = if ep.is_default { '*' } else { ' ' };
    let mute = match ep.muted {
        Some(true) => "MUTED",
        Some(false) => "live ",
        None => "  ?  ",
    };
    let vol = match ep.volume {
        Some(v) => format!("{:>5.1}%", v * 100.0),
        None => "    ? ".into(),
    };
    format!("{marker} [{mute}] {vol}  {}\n      id: {}", ep.name, ep.id)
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
    }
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
}
