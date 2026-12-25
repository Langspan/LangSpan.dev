use crate::{
    Error,
    checks::landing::{
        self,
        consent::{Question, Standing, standing},
    },
};
use std::path::Path;

pub(crate) fn line(state_dir: &Path, form: &[&str]) -> Result<u8, Error> {
    let is_on = form.first() == Some(&"on");
    let here = std::env::current_dir()?;
    let done = landing::line(state_dir, &here, form, &mut |said| println!("{said}"))?;
    if is_on
        && form.last() != Some(&"everywhere")
        && let Standing::Asks(question) = standing(state_dir, &here, true)?
    {
        asks(&question)?;
    }
    Ok(done)
}

fn asks(question: &Question) -> Result<(), Error> {
    println!("\n{}", question.text);
    if !super::ready::on_a_terminal() {
        println!(
            "Until you agree, nothing is checked or pushed. To agree, run `langspan line on` where you can answer: with its output on your terminal too."
        );
        return Ok(());
    }
    let agrees = super::confirmed("Agree? [y/N] ", false)?;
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
