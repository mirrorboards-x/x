pub struct Request {}
pub struct Item {}
pub struct Response {}
pub enum Error {}

pub async fn handler<'a>(_context: &'a (), _ports: &'a ServicePortsRead, _request: Request) {}
