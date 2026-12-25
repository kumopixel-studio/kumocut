use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use kumocut_ui::launch_preview_window;

fn parse_project_arg() -> Result<PathBuf, String> {
    let mut args = env::args_os().skip(1);
    let mut project: Option<PathBuf> = None;

    while let Some(arg) = args.next() {
        let s = arg.to_string_lossy();
        if s == "--project" || s == "-p" {
            let next = args
                .next()
                .ok_or_else(|| "missing path after --project".to_string())?;
            project = Some(PathBuf::from(next));
        } else if s == "--help" || s == "-h" {
            return Err(
                "Usage: kumocut-ui [--project <path/to/project.timeline.json>]".to_string(),
            );
        } else if project.is_none() {
            project = Some(PathBuf::from(arg));
        }
    }

    project
        .ok_or_else(|| "Usage: kumocut-ui [--project <path/to/project.timeline.json>]".to_string())
}

fn main() -> ExitCode {
    let project_path = match parse_project_arg() {
        Ok(p) => p,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::FAILURE;
        }
    };

    if let Err(err) = launch_preview_window(&project_path) {
        eprintln!("kumocut-ui error: {err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}
