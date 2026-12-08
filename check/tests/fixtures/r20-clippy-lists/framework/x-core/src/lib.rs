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
}
