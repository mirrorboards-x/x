//! The ports.

pub trait NetworkRead {
    fn read(&self) -> String;
}

pub trait Network: NetworkRead {
    fn command(&self, context: &x_core::CallContext) -> String;
}

pub trait Clock {
    fn now(&self) -> u64;
}

pub trait FilesRead {
    fn read(&self, path: &str) -> Vec<u8>;
}

pub trait Files: FilesRead {
    fn write(&self, path: &str, bytes: &[u8]);
}

pub trait ConnectionRead {
    fn open_reading(&self, address: &str) -> Vec<u8>;
}

pub trait Connection: ConnectionRead {
    fn open_changing(&self, address: &str) -> Vec<u8>;
}

pub trait Randomness {
    fn bytes(&self, length: usize) -> Vec<u8>;
}

pub trait SignerRead {
    fn keys(&self) -> Vec<String>;
}

pub trait Signer: SignerRead {
    fn approve(&self) -> Vec<u8>;
}

/// What a router's ports are made from; routers implement it, hosts never.
pub trait FromCallPorts {
    fn from_call_ports() -> Self;
}

pub trait Printer {
    fn print(&self, text: &str);
}
