use super::options::no_unused_options;
use crate::{
    Error,
    checks::landing::{
        self,
        consent::{Question, Standing, standing},
    },
};
use std::{collections::BTreeMap, io::IsTerminal, path::Path};

pub fn line(
    state_dir: &Path,
    form: &[&str],
    options: &mut BTreeMap<String, String>,
) -> Result<u8, Error> {
    let is_on = form.first() == Some(&"on");
    let yes = is_on && options.remove("--yes").is_some();
    no_unused_options(options)?;
    let here = std::env::current_dir()?;
    let done = landing::line(state_dir, &here, form, &mut |said| println!("{said}"))?;
    if is_on && let Standing::Asks(question) = standing(state_dir, &here, true)? {
        asks(&question, yes)?;
    }
    Ok(done)
}

fn asks(question: &Question, yes: bool) -> Result<(), Error> {
    println!("\n{}", question.text);
    let terminal = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    if !yes && !terminal {
        println!("Until you agree, nothing is checked or pushed. To agree: langspan line on --yes");
        return Ok(());
    }
    let agrees = yes || super::confirmed("Agree? [y/N] ", false)?;
    println!("{}", question.answer(agrees)?);
    Ok(())
}

pub(super) fn show_in_setup(question: Option<&Question>) {
    if let Some(question) = question {
        println!("  {}", question.text.replace('\n', "\n  "));
    }
}

pub(super) fn agreed_in_setup(question: &Question) {
    match question.answer(true) {
        Ok(said) => println!("{said}"),
        Err(why) => println!("Nothing is pushed here yet: {why}"),
    }
}
