//! What every suite reports: the promises a port broke and what the suite saw instead.

use std::fmt;

use x_core::Failure;

/// What the suite saw instead of what one promise says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Broken(String);

impl Broken {
    pub fn new(seen: impl Into<String>) -> Self {
        Self(seen.into())
    }
}

/// A port call that failed where the promise expects it to work.
impl From<Failure> for Broken {
    fn from(failure: Failure) -> Self {
        Self(format!("the port failed: {failure}"))
    }
}

/// Broken unless `seen` is `expected`; `what` says what was looked at.
pub(crate) fn expect_equal<T>(what: &str, seen: T, expected: T) -> Result<(), Broken>
where
    T: fmt::Debug + PartialEq,
{
    if seen != expected {
        return Err(Broken::new(format!(
            "{what}: expected {expected:?}, seen {seen:?}"
        )));
    }

    Ok(())
}

/// Broken unless `holds`; `what` says what should hold.
pub(crate) fn expect(holds: bool, what: &str) -> Result<(), Broken> {
    if !holds {
        return Err(Broken::new(format!("expected that {what}, but it did not")));
    }

    Ok(())
}

/// One promise of a port that an implementation broke.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokenPromise {
    pub promise: &'static str,
    pub seen: String,
}

/// The promises of one port that an implementation broke; never empty.
#[derive(Clone, PartialEq, Eq)]
pub struct PortNotConforming {
    pub port: &'static str,
    pub broken: Vec<BrokenPromise>,
}

impl fmt::Debug for PortNotConforming {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            formatter,
            "the {} port broke {} promises:",
            self.port,
            self.broken.len()
        )?;

        for broken in &self.broken {
            writeln!(formatter, "  {}: {}", broken.promise, broken.seen)?;
        }

        Ok(())
    }
}

/// The promises checked so far for one port.
pub(crate) struct Suite {
    port: &'static str,
    broken: Vec<BrokenPromise>,
}

impl Suite {
    pub(crate) fn new(port: &'static str) -> Self {
        Self {
            port,
            broken: Vec::new(),
        }
    }

    pub(crate) fn record(&mut self, promise: &'static str, outcome: Result<(), Broken>) {
        if let Err(Broken(seen)) = outcome {
            self.broken.push(BrokenPromise { promise, seen });
        }
    }

    pub(crate) fn end(self) -> Result<(), PortNotConforming> {
        if self.broken.is_empty() {
            return Ok(());
        }

        Err(PortNotConforming {
            port: self.port,
            broken: self.broken,
        })
    }
}
