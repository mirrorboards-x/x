pub use crate::routes::_stream::wrong_ports::{Error, Request};

pub struct Response {}

pub async fn handler(_request: Request) -> Response {
    Response {}
}
