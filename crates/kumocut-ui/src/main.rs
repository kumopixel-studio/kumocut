use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use kumocut_ui::{launch_preview_window, launch_web_studio};

const DEFAULT_PROJECT_PATH: &str = "kumocut-workspace.timeline.json";
const USAGE: &str =
    "Usage: kumocut-ui [--web|--headless] [--project <path/to/project.timeline.json>]";

enum CliAction {
    Help,
    Launch { project: PathBuf, web: bool },
}

fn parse_project_arg() -> Result<CliAction, String> {
    let mut args = env::args_os().skip(1);
    let mut project: Option<PathBuf> = None;
    let mut web = false;

    while let Some(arg) = args.next() {
        let s = arg.to_string_lossy();
        if s == "--project" || s == "-p" {
            let next = args
                .next()
                .ok_or_else(|| format!("missing path after {s}\n{USAGE}"))?;
            project = Some(PathBuf::from(next));
        } else if s == "--web" || s == "--headless" {
            web = true;
        } else if s == "--help" || s == "-h" {
            return Ok(CliAction::Help);
        } else if s.starts_with('-') {
            return Err(format!("unknown flag: {s}\n{USAGE}"));
        } else if project.is_none() {
            project = Some(PathBuf::from(arg));
        } else {
            return Err(format!("unexpected extra argument: {s}\n{USAGE}"));
        }
    }

    Ok(CliAction::Launch {
        project: project.unwrap_or_else(|| PathBuf::from(DEFAULT_PROJECT_PATH)),
        web,
    })
}

fn main() -> ExitCode {
    let (project_path, web) = match parse_project_arg() {
        Ok(CliAction::Help) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Ok(CliAction::Launch { project, web }) => (project, web),
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::FAILURE;
        }
    };

    let res = if web {
        launch_web_studio(&project_path)
    } else {
        launch_preview_window(&project_path)
    };
    if let Err(err) = res {
        eprintln!("kumocut-ui error: {err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}
