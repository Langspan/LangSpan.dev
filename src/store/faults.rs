#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FaultPoint {
    AfterWal,
    AfterFreshSchema,
    AfterNewestWriter,
    BeforeBoot,
}

#[derive(Debug)]
pub(crate) struct Injected(pub(crate) FaultPoint);

impl std::fmt::Display for Injected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "injected fault at {:?}", self.0)
    }
}

impl std::error::Error for Injected {}

pub(crate) trait Faults {
    fn at(&self, point: FaultPoint) -> Result<(), Injected>;
}

pub(crate) struct NoFaults;

impl Faults for NoFaults {
    fn at(&self, _: FaultPoint) -> Result<(), Injected> {
        Ok(())
    }
}

pub(crate) struct StoreEnv<'a> {
    pub(crate) clock_ms: Option<u64>,
    pub(crate) wall_ms: Box<dyn Fn() -> u64 + Send>,
    pub(crate) faults: &'a dyn Faults,
    pub(crate) build_version: &'a str,
}
