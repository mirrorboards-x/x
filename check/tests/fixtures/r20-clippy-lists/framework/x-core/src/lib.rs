#![allow(clippy::disallowed_methods)]
//! The call context.

pub struct CallContextOptions {
    pub network: Option<String>,
}

pub struct CallContext {
    network: Option<String>,
}

impl CallContext {
    pub fn new(options: CallContextOptions) -> Self {
        Self {
            network: options.network,
        }
    }

    pub fn network(&self) -> Option<&str> {
        self.network.as_deref()
    }

    #[allow(clippy::style)]
    pub fn by_a_group(&self) {}

    #[cfg_attr(not(test), expect(clippy::disallowed_types))]
    pub fn inside_cfg_attr(&self) {}
}

#[allow(warnings)]
pub fn every_warning() {}

#[allow(clippy::restriction, reason = "a group of the lists' lints")]
pub mod restricted {}
