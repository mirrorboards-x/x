use std::cell::Cell;

static CALLS: u64 = 0;
static mut LAST: u64 = 0;

thread_local! {
    static SEEN: Cell<u64> = const { Cell::new(0) };
}

pub struct Request {}

pub async fn handler(_request: Request) -> u64 {
    unsafe { LAST }
}
