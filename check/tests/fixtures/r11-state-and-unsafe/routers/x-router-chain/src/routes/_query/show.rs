use std::cell::Cell;

static CALLS: u64 = 0;
static mut LAST: u64 = 0;

thread_local! {
    static SEEN: Cell<u64> = const { Cell::new(0) };
}

lazy_static::lazy_static! {
    static ref NAMES: Vec<&'static str> = Vec::new();
}

pub struct Request {}

pub async fn handler(_request: Request) -> u64 {
    let _ = std::convert::identity!(unsafe { LAST });
    unsafe { LAST }
}

include!("stash.txt");

#[path = "elsewhere.txt"]
mod elsewhere;

#[cfg_attr(test, path = "other.txt")]
mod other;

macro_rules! hidden {
    () => {
        #[path = "hidden.txt"]
        mod hidden;
        const _: &str = core::include_str!("secret.txt");
    };
}
