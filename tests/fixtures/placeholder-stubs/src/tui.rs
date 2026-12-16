#[cfg(test)]
mod tests;
pub(crate) mod keys;

pub fn hint() -> &'static str {
    "Swarm view coming soon"
}

mod brace;
mod draw;
mod inline;
mod progress;
#[cfg(test)]
mod fixtures;

mod pane {
    #[cfg(test)]
    mod progress {}
}

include!("tui/banner.rs");
