//! Spaces (skeleton of lane 0).

mod notifier;
mod permit;

pub(crate) use notifier::Notifier;

use crate::oauth::{Errand, Memory, hold};
use crate::respond::{App, Credentials, Response, refusal};
use solarpds_http::Request;
use std::io::Read;
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard};

/// What a method takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Takes {
    Nothing,
    Json(usize),
    File(u64),
}

/// What came with a request besides its head.
pub(crate) enum Given<'a> {
    Nothing,
    Json(&'a [u8]),
    Body(&'a mut dyn Read),
}

/// What is needed of a request's head.
#[derive(Debug, Clone)]
pub(crate) struct Call {
    pub name: &'static str,
    pub method: &'static Method,
    pub query: Option<String>,
    pub credentials: Credentials,
    pub from: Option<IpAddr>,
}

impl Call {
    pub(crate) fn takes(&self) -> Takes {
        self.method.takes
    }
}

/// Who is asking.
#[derive(Debug, Clone)]
pub(crate) enum Caller {
    Nobody,
    #[allow(dead_code)]
    Account(crate::respond::Auth),
}

impl Caller {
    pub(crate) fn is_account(&self) -> bool {
        matches!(self, Caller::Account(_))
    }
}

/// What every handler works with.
#[derive(Clone, Copy)]
pub(crate) struct Office<'a> {
    app: &'a Mutex<App>,
    pub memory: &'a Memory,
    pub notifier: &'a Notifier,
}

impl<'a> Office<'a> {
    pub(crate) fn new(
        app: &'a Mutex<App>,
        memory: &'a Memory,
        notifier: &'a Notifier,
    ) -> Office<'a> {
        Office {
            app,
            memory,
            notifier,
        }
    }
    pub(crate) fn app(&self) -> MutexGuard<'a, App> {
        hold(self.app)
    }
    pub(crate) fn errand(&self, call: &Call) -> Errand<'a> {
        Errand::for_spaces(self.memory, call.from)
    }
}

type Handler =
    fn(Office<'_>, &Call, &Caller, Given<'_>) -> Result<Response, crate::respond::Failure>;

/// One method.
pub(crate) struct Method {
    pub reads: bool,
    pub takes: Takes,
    pub writes: bool,
    pub handler: Handler,
}

impl std::fmt::Debug for Method {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Method")
    }
}

fn not_yet(
    office: Office<'_>,
    call: &Call,
    _: &Caller,
    given: Given<'_>,
) -> Result<Response, crate::respond::Failure> {
    // The errand and the store are never held together.
    let mut errand = office.errand(call);
    let told = errand.ask(
        &crate::oauth::Ask {
            method: "GET",
            url: "https://app.example.com/",
            authorization: None,
            json: &[],
        },
        std::time::Duration::from_secs(10),
    );
    drop(errand);
    let _ = told.map(|t| t.status);
    let mut bytes = Vec::new();
    if let Given::Body(body) = given {
        let _ = body.read_to_end(&mut bytes);
    }
    let app = office.app();
    let _ = app.store().power();
    office.notifier.poke();
    drop(app);
    Ok(refusal(501, "MethodNotImplemented", call.name))
}

static LIST: Method = Method {
    reads: true,
    takes: Takes::Nothing,
    writes: false,
    handler: not_yet,
};
static WRITE: Method = Method {
    reads: false,
    takes: Takes::Json(1 << 20),
    writes: true,
    handler: not_yet,
};
static IMPORT: Method = Method {
    reads: false,
    takes: Takes::File(128 << 20),
    writes: true,
    handler: not_yet,
};

/// The table.
fn method(nsid: &str) -> Option<(&'static str, &'static Method)> {
    Some(match nsid {
        "com.atproto.space.listSpaces" => ("com.atproto.space.listSpaces", &LIST),
        "com.atproto.space.createRecord" => ("com.atproto.space.createRecord", &WRITE),
        "com.atproto.space.importRepo" => ("com.atproto.space.importRepo", &IMPORT),
        _ => return None,
    })
}

pub(crate) fn call(
    request: &Request<'_>,
    credentials: &Credentials,
    from: &dyn Fn() -> Option<IpAddr>,
) -> Option<Call> {
    let nsid = request.path.strip_prefix("/xrpc/")?;
    if request.method == "OPTIONS" {
        return None;
    }
    let (name, method) = method(nsid)?;
    let _ = method.reads;
    Some(Call {
        name,
        method,
        query: request.query.map(str::to_owned),
        credentials: credentials.clone(),
        from: from(),
    })
}

pub(crate) fn admit(office: Office<'_>, call: &Call) -> Result<Caller, Box<Response>> {
    if call.method.writes
        && let Some(refused) = crate::respond::writes_closed(&office.app(), call.name)
    {
        return Err(Box::new(refused));
    }
    let _ = &call.query;
    Ok(Caller::Nobody)
}

pub(crate) fn answer(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    given: Given<'_>,
) -> Response {
    (call.method.handler)(office, call, caller, given)
        .unwrap_or_else(|failure| crate::respond::failed(&failure))
}
