#[derive(Clone, Copy)]
pub struct Money(pub u64);

pub trait Priced {
    fn price(&self) -> Money;
}

impl Priced for Money {
    fn price(&self) -> Money {
        *self
    }
}

pub fn empty() -> crate::cart::State {
    crate::cart::State::Open
}
