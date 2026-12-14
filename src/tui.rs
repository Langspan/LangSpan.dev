pub mod fixtures;
#[cfg(test)]
pub(crate) mod harness;
mod header;
pub mod model;
pub mod motion;
mod progress;
pub mod shell;
#[cfg(test)]
mod tests;
pub mod view;

#[cfg(test)]
mod drawer;
#[cfg(test)]
mod map;

pub use model::{
    App, Bucket, Fixture, HostStatus, LAYOUTS, Proof, Relation, STAGES, SetupStep, SetupTarget,
    State, SwarmLaunch, Wait, Worker, detect_hosts,
};
pub use motion::{Motion, Palette};
pub use view::render;

pub mod new_swarm;
pub mod onboarding;
#[cfg(test)]
mod wiring_tests;
