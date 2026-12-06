#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{net::TcpListener as StdTcpListener, sync::Mutex};
use keyring::Entry;
use rand::RngCore;
use tauri::{Manager, RunEvent};
use tokio::sync::oneshot;

struct ApiShutdown(Mutex<Option<oneshot::Sender<()>>>);

const CACHE_KEY_SERVICE: &str = "co.future.desktop";
const CACHE_KEY_ACCOUNT: &str = "private-query-cache-aes-gcm-v1";

fn is_valid_cache_key(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Return a 256-bit cache key held by the OS credential store.
/// The key is never written to the webview's local storage or IndexedDB.
#[tauri::command]
fn get_or_create_query_cache_key() -> Result<String, String> {
    let entry = Entry::new(CACHE_KEY_SERVICE, CACHE_KEY_ACCOUNT)
        .map_err(|error| format!("OS credential store unavailable: {error}"))?;

    match entry.get_password() {
        Ok(key) if is_valid_cache_key(&key) => Ok(key),
        Ok(_) => Err("Stored Future cache key is malformed; refusing to replace it".into()),
        Err(keyring::Error::NoEntry) => {
            let mut bytes = [0_u8; 32];
            rand::rngs::OsRng.fill_bytes(&mut bytes);
            let key = bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
            entry.set_password(&key)
                .map_err(|error| format!("Could not protect Future cache key in OS credential store: {error}"))?;
            Ok(key)
        }
        Err(error) => Err(format!("Could not read Future cache key from OS credential store: {error}")),
    }
}

#[cfg(test)]
mod cache_key_tests {
    use super::is_valid_cache_key;

    #[test]
    fn accepts_only_256_bit_hex_keys() {
        assert!(is_valid_cache_key(&"ab".repeat(32)));
        assert!(!is_valid_cache_key(&"ab".repeat(31)));
        assert!(!is_valid_cache_key(&"xz".repeat(32)));
    }
}

fn main() {
    let application = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![get_or_create_query_cache_key])
        .setup(|app| {
            // Reserve the loopback port synchronously before the webview loads.
            // This prevents the UI from racing the embedded API startup.
            let listener = StdTcpListener::bind(("127.0.0.1", 8080)).map_err(|error| {
                Box::new(std::io::Error::new(
                    error.kind(),
                    format!(
                        "Future could not start its local API on 127.0.0.1:8080: {error}. Close the process using that port before opening Future."
                    ),
                )) as Box<dyn std::error::Error>
            })?;
            listener.set_nonblocking(true)?;

            let (shutdown_tx, shutdown_rx) = oneshot::channel();
            app.manage(ApiShutdown(Mutex::new(Some(shutdown_tx))));

            tauri::async_runtime::spawn(async move {
                let listener = tokio::net::TcpListener::from_std(listener)
                    .expect("the Future API listener must be created inside the Tauri runtime");
                if let Err(error) = axum::serve(
                    listener,
                    future_api::app(future_api::AppState::default()),
                )
                .with_graceful_shutdown(async {
                    let _ = shutdown_rx.await;
                })
                .await
                {
                    eprintln!("Future local API stopped unexpectedly: {error}");
                }
            });

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to initialize Future desktop");

    application.run(|handle, event| {
        if let RunEvent::Exit = event {
            if let Some(state) = handle.try_state::<ApiShutdown>() {
                if let Ok(mut sender) = state.0.lock() {
                    if let Some(sender) = sender.take() {
                        let _ = sender.send(());
                    }
                }
            }
        }
    });
}
