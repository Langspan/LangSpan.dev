//! Let a command clean up on termination, then resume normal CLI signal behavior.
pub(crate) use crate::process::exit_signals::ExitSignals;

#[cfg(test)]
mod tests {
    use super::*;
    use signal_hook::consts::SIGTERM;
    use std::{os::unix::process::ExitStatusExt, process::Command};

    #[test]
    fn termination_resumes_after_the_last_screen_exits() {
        const CHILD: &str = "LANGSPAN_TEST_EXIT_SIGNALS_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let outer = ExitSignals::install().unwrap();
            let inner = ExitSignals::install().unwrap();
            drop(inner);
            signal_hook::low_level::raise(SIGTERM).unwrap();
            assert!(outer.requested());
            drop(outer);
            signal_hook::low_level::raise(SIGTERM).unwrap();
            panic!("SIGTERM was swallowed after returning to the normal CLI");
        }
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "cli::exit_signals::tests::termination_resumes_after_the_last_screen_exits",
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert_eq!(status.signal(), Some(SIGTERM));
    }
}
