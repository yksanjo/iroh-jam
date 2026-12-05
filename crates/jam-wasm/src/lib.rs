//! Browser bindings. The whole iroh node (endpoint + gossip) runs inside the
//! page as Wasm. Browsers can't do raw UDP, so iroh connects through relays
//! over WebSocket. Everything else (keys, gossip, signatures) is the same as
//! native.

use std::rc::Rc;

use iroh::{Endpoint, endpoint::presets};
use jam_core::{Jam, JamEvent, JamTicket};
use js_sys::Promise;
use tokio::sync::{Mutex, mpsc::UnboundedReceiver};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::future_to_promise;

#[wasm_bindgen(start)]
pub fn init() {
    console_error_panic_hook::set_once();
}

fn js_err(e: impl std::fmt::Display) -> JsValue {
    JsError::new(&e.to_string()).into()
}

/// Start a new jam, or join one when `ticket` is a `jam…` string.
#[wasm_bindgen(js_name = startJam)]
pub async fn start_jam(ticket: Option<String>) -> Result<JamHandle, JsValue> {
    let ticket = ticket
        .filter(|t| !t.trim().is_empty())
        .map(|t| t.parse::<JamTicket>())
        .transpose()
        .map_err(js_err)?;
    let endpoint = Endpoint::bind(presets::N0).await.map_err(js_err)?;
    // Wait for the relay so our ticket contains a reachable address.
    endpoint.online().await;
    let (jam, events) = Jam::start(endpoint, ticket).await.map_err(js_err)?;
    Ok(JamHandle {
        jam: Rc::new(jam),
        events: Rc::new(Mutex::new(events)),
    })
}

#[wasm_bindgen]
pub struct JamHandle {
    jam: Rc<Jam>,
    events: Rc<Mutex<UnboundedReceiver<JamEvent>>>,
}

/// Run an async jam operation and hand JS a Promise.
fn op<F, Fut>(jam: &Rc<Jam>, f: F) -> Promise
where
    F: FnOnce(Rc<Jam>) -> Fut + 'static,
    Fut: std::future::Future<Output = anyhow::Result<()>> + 'static,
{
    let jam = jam.clone();
    future_to_promise(async move {
        f(jam).await.map_err(js_err)?;
        Ok(JsValue::UNDEFINED)
    })
}

#[wasm_bindgen]
impl JamHandle {
    pub fn ticket(&self) -> String {
        self.jam.ticket().to_string()
    }

    /// Short form of our endpoint id.
    pub fn id(&self) -> String {
        self.jam.endpoint().id().fmt_short().to_string()
    }

    pub fn toggle(&self, row: usize, step: usize) -> Promise {
        op(&self.jam, move |j| async move { j.toggle(row, step).await })
    }

    #[wasm_bindgen(js_name = setBpm)]
    pub fn set_bpm(&self, bpm: u16) -> Promise {
        op(&self.jam, move |j| async move { j.set_bpm(bpm).await })
    }

    pub fn hit(&self, row: usize) -> Promise {
        op(&self.jam, move |j| async move { j.hit(row).await })
    }

    #[wasm_bindgen(js_name = setName)]
    pub fn set_name(&self, name: String) -> Promise {
        op(&self.jam, move |j| async move { j.set_name(&name).await })
    }

    /// Resolves with the next event as a JSON string, or `null` once closed.
    #[wasm_bindgen(js_name = nextEvent)]
    pub fn next_event(&self) -> Promise {
        let events = self.events.clone();
        future_to_promise(async move {
            match events.lock().await.recv().await {
                Some(ev) => Ok(JsValue::from_str(
                    &serde_json::to_string(&ev).map_err(js_err)?,
                )),
                None => Ok(JsValue::NULL),
            }
        })
    }
}
