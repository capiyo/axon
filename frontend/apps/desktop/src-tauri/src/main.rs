#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use keyring::Entry;
use rand::RngCore;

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
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![get_or_create_query_cache_key])
        .run(tauri::generate_context!())
        .expect("failed to initialize Future desktop");
}
