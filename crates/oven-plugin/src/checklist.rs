//! The driver owns committed state. Policy only evaluates snapshots.
#[derive(Clone, Copy)]
pub enum Phase {
    Begin,
    Request,
    Accepted,
    Round,
}
pub struct Checklist<'a> {
    pub phase: Phase,
    pub mode: &'a str,
    pub misses: u8,
    pub nonempty: bool,
    pub finished: bool,
    pub changed: bool,
}
#[derive(Default)]
pub struct Decision<'a> {
    pub misses: u8,
    pub reminder: Option<&'a str>,
    pub show: bool,
    pub dismiss: bool,
}
pub trait Policy: Send + Sync {
    fn evaluate(&self, state: Checklist<'_>) -> Decision<'_>;
}
