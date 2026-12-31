//! Keeps the files in the browser's database (IndexedDB), and hands over downloads.
//!
//! All files are read when the page opens and are in memory from then on; what changes is written
//! back. The user's browser is the only place they are.

use crate::message;
use funk_foundry_core::files;
use js_sys::{Array, Reflect, Uint8Array};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    Blob, HtmlAnchorElement, IdbDatabase, IdbOpenDbRequest, IdbRequest, IdbTransactionMode, Url,
};

const DATABASE: &str = "funk-foundry";
const FILES: &str = "files";

pub struct Storage {
    database: Option<IdbDatabase>,
    problem: Rc<RefCell<Option<String>>>,
}

/// Waits for a request to be answered.
async fn answer(request: &IdbRequest) -> Result<JsValue, JsValue> {
    let asked = js_sys::Promise::new(&mut |resolve, reject| {
        request.set_onsuccess(Some(&resolve));
        request.set_onerror(Some(&reject));
    });
    JsFuture::from(asked).await?;
    request.result()
}

async fn open() -> Result<IdbDatabase, JsValue> {
    let factory = web_sys::window()
        .ok_or("no window")?
        .indexed_db()?
        .ok_or("no database")?;
    let request: IdbOpenDbRequest = factory.open_with_u32(DATABASE, 1)?;
    let making = request.clone();
    let make = Closure::once(move || {
        if let Ok(database) = making.result() {
            // It is new, so there is no store by this name yet.
            let _ = database
                .unchecked_into::<IdbDatabase>()
                .create_object_store(FILES);
        }
    });
    request.set_onupgradeneeded(Some(make.as_ref().unchecked_ref()));
    let database: IdbDatabase = answer(&request).await?.unchecked_into();
    let store = database.transaction_with_str(FILES)?.object_store(FILES)?;
    let (names, kept) = (store.get_all_keys()?, store.get_all()?);
    let names = Array::from(&answer(&names).await?);
    let kept = Array::from(&answer(&kept).await?);
    for (name, file) in names.iter().zip(kept.iter()) {
        let bytes = Reflect::get(&file, &"bytes".into())?;
        let changed = Reflect::get(&file, &"changed".into())?.as_f64();
        if let Some(name) = name.as_string() {
            let bytes = Uint8Array::new(&bytes).to_vec();
            files::restore(name.into(), bytes, changed.unwrap_or(0.0) as u64);
        }
    }
    Ok(database)
}

impl Storage {
    /// Reads what an earlier visit kept. Without a database, as in some private windows, the app
    /// works all the same and says that nothing is kept.
    pub async fn open() -> Self {
        let (database, problem) = match open().await {
            Ok(database) => (Some(database), None),
            Err(error) => (
                None,
                Some(format!(
                    "This browser will not keep your songs: {}",
                    message(&error)
                )),
            ),
        };
        Self {
            database,
            problem: Rc::new(RefCell::new(problem)),
        }
    }

    /// Something to tell the user, once.
    pub fn problem(&self) -> Option<String> {
        self.problem.borrow_mut().take()
    }

    /// Writes back what changed.
    pub fn save(&self) -> Result<(), String> {
        let changes = files::take_changes();
        let Some(database) = self.database.as_ref().filter(|_| !changes.is_empty()) else {
            return Ok(());
        };
        let failed = |error: JsValue| format!("The browser did not save: {}", message(&error));
        let write = || -> Result<(), JsValue> {
            let transaction =
                database.transaction_with_str_and_mode(FILES, IdbTransactionMode::Readwrite)?;
            let store = transaction.object_store(FILES)?;
            for (path, file) in changes {
                let name = path.to_string_lossy().into_owned().into();
                let Some((bytes, changed)) = file else {
                    store.delete(&name)?;
                    continue;
                };
                let kept = js_sys::Object::new();
                Reflect::set(&kept, &"bytes".into(), &Uint8Array::from(&bytes[..]))?;
                Reflect::set(&kept, &"changed".into(), &(changed as f64).into())?;
                store.put_with_key(&kept, &name)?;
            }
            let problem = Rc::clone(&self.problem);
            // Such as when the disk is full, which only shows at the end.
            let aborted = Closure::once_into_js(move || {
                *problem.borrow_mut() =
                    Some("The browser did not save: is there room on the disk?".into());
                agg_gui::animation::signal_async_state_change();
            });
            transaction.set_onabort(Some(aborted.unchecked_ref()));
            Ok(())
        };
        write().map_err(failed)
    }
}

/// Gives finished recordings and exports to the user.
pub fn hand_over_downloads() {
    for (name, bytes) in files::take_downloads() {
        if let Err(error) = hand_over(&name, &bytes) {
            web_sys::console::error_1(&error);
        }
    }
}

fn hand_over(name: &str, bytes: &[u8]) -> Result<(), JsValue> {
    let blob = Blob::new_with_u8_array_sequence(&Array::of1(&Uint8Array::from(bytes)))?;
    let url = Url::create_object_url_with_blob(&blob)?;
    let document = web_sys::window()
        .and_then(|w| w.document())
        .ok_or("no page")?;
    let link: HtmlAnchorElement = document.create_element("a")?.unchecked_into();
    link.set_href(&url);
    link.set_download(name);
    link.click();
    // The browser reads the file after this returns, so its address must outlive the click.
    let window = web_sys::window().ok_or("no window")?;
    let forget = Closure::once_into_js(move || {
        let _ = Url::revoke_object_url(&url);
    });
    window.set_timeout_with_callback_and_timeout_and_arguments_0(forget.unchecked_ref(), 60_000)?;
    Ok(())
}
