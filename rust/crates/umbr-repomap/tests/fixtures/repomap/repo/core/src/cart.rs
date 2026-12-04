use crate::price::{Money, Priced};
use std::collections::BTreeMap;

/// What a customer has picked.
pub struct Cart {
    pub lines: BTreeMap<String, u32>,
    total: Money,
}

pub enum State {
    Open,
    Paid(Money),
}

impl Cart {
    pub fn add(&mut self, name: &str) {
        *self.lines.entry(name.to_string()).or_default() += 1;
    }

    pub fn total(&self) -> Money {
        self.total.price()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn nothing() {}
}
