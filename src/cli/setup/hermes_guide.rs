//! Explicit setup for the Hermes profile selected by this home.
use super::{
    Mode, Planned, UserHome, brand, confirmed, hermes_plan, plan::FileOutput, user_hook_options,
};
use crate::install::{self, Vendor, hermes_profile};
use std::path::Path;

/// Discover the profile without reading its settings unless the user selects it.
pub(super) fn available(home: &UserHome) -> bool {
    std::fs::symlink_metadata(home.files(Vendor::Hermes).hooks).is_ok_and(|entry| entry.is_file())
}

pub(super) fn run(home: &UserHome, state: &Path) -> Result<bool, crate::Error> {
    let files = home.files(Vendor::Hermes);
    let mut registration = user_hook_options(&mut Default::default(), state)?;
    registration.executable = install::installed_executable(&std::env::current_exe()?)?;
    let plan = hermes_plan(&files, Some(&registration))?;
    let Planned::Text(Some(existing), _) = &plan.1 else {
        return Err(format!("Hermes profile settings are missing at {}. Start Hermes once, then run langspan again.", files.hooks.display()).into());
    };
    brand::heading("Hermes profile hooks");
    if hermes_profile::installed(existing)?
        .is_some_and(|block| !hermes_profile::names_state_dir(&block, state))
    {
        println!(
            "The hooks in {} use a different coordinator.",
            brand::literal(files.hooks.display())
        );
        println!("To switch this profile, preview the change with");
        let command =
            crate::install::user_install::detect::install_command(Vendor::Hermes, home, state);
        println!("  {}", brand::literal(command.replacen(" --apply", "", 1)));
        return Ok(false);
    }
    let plans = [plan];
    let output = FileOutput {
        home,
        mode: Mode::GuidePreview,
    };
    println!("Set up four LangSpan hooks for Hermes sessions using this profile.");
    if output.host_files(&plans, true)? == 0 {
        println!("The profile hooks are already set up.");
    } else {
        if !confirmed("Apply these changes? [Y/n]", None)? {
            println!("Nothing was changed.");
            return Ok(false);
        }
        // Apply the exact bytes reviewed above. The guarded writer refuses
        // to overwrite a concurrent edit to the profile.
        FileOutput {
            home,
            mode: Mode::GuideApply,
        }
        .host_files(&plans, true)?;
        println!("Saved the profile hooks.");
    }
    println!("Start an interactive Hermes session and approve its hook prompts.");
    println!("Check the approvals with hermes hooks list.");
    Ok(true)
}
