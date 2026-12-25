//! Bare `langspan`: who is at work once a tool is connected, else
//! what `langspan setup` would do. It asks nothing and changes no file.
use super::UserHome;
use crate::install::{self, Vendor, grok, user_install::detect};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub(crate) fn overview(home_option: Option<&String>) -> Result<(), crate::Error> {
    let home = UserHome::new(home_option.map(PathBuf::from))?;
    let state = std::path::absolute(home.state_dir(None))?;
    let (connected, missing) = tools(&home, &state);
    if connected.is_empty() {
        return plan(&home, &missing);
    }
    super::start_for(Some(&home), &state, Instant::now() + Duration::from_secs(5));
    let asked = crate::protocol::Request::new("read", langspan_core::Command::Status);
    match crate::ipc::client::call(&state, &asked)?.outcome {
        langspan_core::Outcome::Status {
            summary: Some(summary),
            ..
        } => crate::cli::render::print_at_work(&summary, &state),
        langspan_core::Outcome::Error { code, message } => {
            return Err(format!("{code}: {message}").into());
        }
        _ => return Err("The coordinator did not return a status summary.".into()),
    }
    let mut tools = format!("Connected: {}\n", connected.join(", "));
    if !missing.is_empty() {
        tools.push_str(&format!(
            "Not connected: {}. Run `langspan setup`.\n",
            missing.join(", ")
        ));
    }
    print(&mut std::io::stdout(), &tools)?;
    Ok(())
}

fn print(out: &mut impl Write, text: &str) -> Result<bool, crate::Error> {
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => Ok(true),
        Err(error)
            if error.kind() == std::io::ErrorKind::BrokenPipe
                || error.raw_os_error() == Some(HUNG_UP) =>
        {
            Ok(false)
        }
        Err(error) => Err(error.into()),
    }
}

const HUNG_UP: i32 = 5;

fn plan(home: &UserHome, found: &[String]) -> Result<(), crate::Error> {
    let mut head =
        "LangSpan is not set up yet. This is what `langspan setup` would do:\n\n".to_owned();
    if !found.is_empty() {
        head.push_str(&format!("Found: {}\n", found.join(", ")));
    }
    if !print(&mut std::io::stdout(), &head)? {
        return Ok(());
    }
    if let Err(error) = super::preview(home) {
        println!("`langspan setup` would stop here: {error}");
    }
    Ok(())
}

fn tools(home: &UserHome, state: &Path) -> (Vec<String>, Vec<String>) {
    let (mut connected, mut missing) = (Vec::new(), Vec::new());
    for vendor in Vendor::ALL {
        let report = detect::inspect(vendor, home, state);
        let current = report.user_install == detect::UserInstall::Current;
        let name = crate::hosts::display_name(report.name);
        if current {
            connected.push(name);
        } else if report.present == Some(true) {
            missing.push(name);
        }
    }
    if let Some(dir) = home.detected_grok_home() {
        let list = if grok_connected(&dir, state) {
            &mut connected
        } else {
            &mut missing
        };
        list.push(crate::hosts::display_name(crate::hosts::vendor::GROK_BUILD));
    }
    (connected, missing)
}

fn grok_connected(dir: &Path, state_dir: &Path) -> bool {
    let Ok(Some(settings)) = install::read(&grok::hooks_path(dir)) else {
        return false;
    };
    let ours = |entry: &serde_json::Value| {
        grok::registration(entry).is_some_and(|hook| {
            install::same_directory(&hook.state_dir, state_dir) && hook.executable.is_file()
        })
    };
    grok::complete(&settings, ours)
}

#[cfg(test)]
mod tests {
    use std::io::{Error, ErrorKind, Write};

    struct Gone(fn() -> Error);

    impl Write for Gone {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err((self.0)())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_reader_that_has_gone_ends_the_status_quietly() {
        for gone in [(|| ErrorKind::BrokenPipe.into()) as fn() -> Error, || {
            Error::from_raw_os_error(super::HUNG_UP)
        }] {
            assert!(!super::print(&mut Gone(gone), "status").unwrap());
        }
        let full = &mut Gone(|| ErrorKind::StorageFull.into());
        assert!(super::print(full, "status").is_err());
        assert!(super::print(&mut Vec::new(), "status").unwrap());
    }
}
