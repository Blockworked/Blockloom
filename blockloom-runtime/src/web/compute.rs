//! Independent jobs in the browser. Only integer tickets enter the Bevy world.
use js_sys::Uint8Array;
use std::{cell::RefCell, collections::HashMap, task::Poll};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    type Pool;
    #[wasm_bindgen(method)]
    fn capacity(this: &Pool) -> u32;
    #[wasm_bindgen(method)]
    fn configure(this: &Pool, name: &str, config: Uint8Array);
    #[wasm_bindgen(method)]
    fn submit(this: &Pool, name: &str, input: Uint8Array) -> u32;
    #[wasm_bindgen(method)]
    fn poll(this: &Pool, id: u32) -> JsValue;
    #[wasm_bindgen(method)]
    fn cancel(this: &Pool, id: u32);
}

/// The first call on each worker and every change of configuration carry the full setup.
pub type Kernel = fn(Option<Vec<u8>>, &[u8]) -> Option<Vec<u8>>;
thread_local! {
    static POOL: RefCell<Option<Pool>> = const { RefCell::new(None) };
    static KERNELS: RefCell<HashMap<&'static str, Kernel>> = RefCell::default();
}

#[wasm_bindgen]
pub fn connect_compute(pool: JsValue) {
    POOL.set(Some(pool.unchecked_into()));
}

/// Register from the engine module's link hook.
pub fn register(name: &'static str, kernel: Kernel) {
    KERNELS.with_borrow_mut(|map| map.insert(name, kernel));
}

#[wasm_bindgen]
pub fn compute_start() {
    crate::api::link_engine_modules();
}

#[wasm_bindgen]
pub fn compute_run(name: &str, config: Option<Vec<u8>>, input: &[u8]) -> Result<Vec<u8>, JsValue> {
    let kernel = KERNELS.with_borrow(|map| map.get(name).copied());
    kernel.and_then(|run| run(config, input)).ok_or_else(|| {
        JsValue::from_str(&format!("Worker could not run {name}: rebuild the player"))
    })
}

pub fn capacity() -> usize {
    POOL.with_borrow(|p| p.as_ref().map_or(0, Pool::capacity) as usize)
}

/// Replace the setup for future jobs. In-flight jobs keep their own snapshot.
pub fn configure(name: &str, config: &[u8]) {
    POOL.with_borrow(|p| {
        if let Some(pool) = p {
            pool.configure(name, Uint8Array::from(config));
        }
    });
}

pub struct Ticket(u32);

/// No queue. Retry next frame if every worker is busy.
pub fn submit(name: &str, input: &[u8]) -> Option<Ticket> {
    POOL.with_borrow(|p| {
        let id = p.as_ref()?.submit(name, Uint8Array::from(input));
        (id != 0).then_some(Ticket(id))
    })
}

impl Ticket {
    /// A stopped pool returns Ready(None). The caller can resume locally.
    pub fn poll(&self) -> Poll<Option<Vec<u8>>> {
        POOL.with_borrow(|p| {
            let Some(pool) = p else {
                return Poll::Ready(None);
            };
            let data = pool.poll(self.0);
            if data.is_undefined() {
                Poll::Pending
            } else {
                Poll::Ready(data.dyn_into::<Uint8Array>().ok().map(|v| v.to_vec()))
            }
        })
    }
}
impl Drop for Ticket {
    fn drop(&mut self) {
        POOL.with_borrow(|p| {
            if let Some(pool) = p {
                pool.cancel(self.0);
            }
        });
    }
}
