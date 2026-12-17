#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use keyring::Entry;
use rand::RngCore;
use reqwest::blocking::Client;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    process::Command,
    thread,
    time::{Duration, Instant},
};
use url::Url;

const CACHE_KEY_SERVICE: &str = "co.future.desktop";
const CACHE_KEY_ACCOUNT: &str = "private-query-cache-aes-gcm-v1";
const GOOGLE_AUTH_ENDPOINT: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_TOKEN_ENDPOINT: &str = "https://oauth2.googleapis.com/token";

fn is_valid_cache_key(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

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

fn random_url_token() -> String {
    let mut bytes = [0_u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn open_system_browser(url: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let result = Command::new("cmd").args(["/C", "start", "", url]).spawn();
    #[cfg(target_os = "macos")]
    let result = Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let result = Command::new("xdg-open").arg(url).spawn();

    result.map(|_| ()).map_err(|error| format!("Could not open the system browser for Google sign-in: {error}"))
}

fn callback_parameters(stream: &mut TcpStream) -> Result<std::collections::HashMap<String, String>, String> {
    stream.set_read_timeout(Some(Duration::from_secs(10))).map_err(|error| error.to_string())?;
    let mut request = Vec::with_capacity(2048);
    let mut chunk = [0_u8; 1024];
    while request.len() < 16 * 1024 {
        let count = stream.read(&mut chunk).map_err(|error| format!("Could not read Google OAuth callback: {error}"))?;
        if count == 0 { break; }
        request.extend_from_slice(&chunk[..count]);
        if request.windows(4).any(|window| window == b"\r\n\r\n") { break; }
    }
    let request_text = String::from_utf8_lossy(&request);
    let request_line = request_text.lines().next().ok_or("Google OAuth callback was empty")?;
    let mut fields = request_line.split_whitespace();
    if fields.next() != Some("GET") {
        return Err("Google OAuth callback used an unsupported HTTP method".into());
    }
    let target = fields.next().ok_or("Google OAuth callback did not include a URL")?;
    let callback = Url::parse(&format!("http://127.0.0.1{target}"))
        .map_err(|_| "Google OAuth callback URL was invalid")?;
    Ok(callback.query_pairs().map(|(key, value)| (key.into_owned(), value.into_owned())).collect())
}

fn callback_response(stream: &mut TcpStream, success: bool) {
    let (status, message) = if success {
        ("200 OK", "Google sign-in completed. You can return to Future.")
    } else {
        ("400 Bad Request", "Google sign-in could not be completed. Return to Future and try again.")
    };
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Future sign-in</title></head><body><h2>{message}</h2><p>You may close this window.</p></body></html>"
    );
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn receive_authorization_code(listener: &TcpListener, expected_state: &str) -> Result<String, String> {
    listener.set_nonblocking(true).map_err(|error| format!("Could not configure OAuth callback listener: {error}"))?;
    let deadline = Instant::now() + Duration::from_secs(180);
    loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let parameters = callback_parameters(&mut stream)?;
                if parameters.get("state").map(String::as_str) != Some(expected_state) {
                    callback_response(&mut stream, false);
                    return Err("Google sign-in state validation failed. Please try again.".into());
                }
                if let Some(error) = parameters.get("error") {
                    callback_response(&mut stream, false);
                    return Err(format!("Google sign-in was declined or blocked: {error}"));
                }
                let code = parameters.get("code").filter(|code| !code.is_empty())
                    .cloned().ok_or("Google did not return an authorization code")?;
                callback_response(&mut stream, true);
                return Ok(code);
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err("Google sign-in timed out after three minutes. Please try again.".into());
                }
                thread::sleep(Duration::from_millis(100));
            }
            Err(error) => return Err(format!("Google OAuth callback listener failed: {error}")),
        }
    }
}

fn validate_id_token_nonce(id_token: &str, expected_nonce: &str) -> Result<(), String> {
    let payload = id_token.split('.').nth(1).ok_or("Google returned a malformed ID token")?;
    let decoded = URL_SAFE_NO_PAD.decode(payload).map_err(|_| "Google returned a malformed ID token")?;
    let claims: Value = serde_json::from_slice(&decoded).map_err(|_| "Google returned unreadable ID-token claims")?;
    if claims.get("nonce").and_then(Value::as_str) != Some(expected_nonce) {
        return Err("Google ID-token nonce validation failed. Please try again.".into());
    }
    Ok(())
}

fn google_desktop_sign_in(client_id: &str) -> Result<String, String> {
    if !client_id.ends_with(".apps.googleusercontent.com") {
        return Err("The desktop Google OAuth client ID is invalid. Use a Google Cloud OAuth client of type Desktop app.".into());
    }

    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|error| format!("Could not start the local Google sign-in callback: {error}"))?;
    let port = listener.local_addr().map_err(|error| error.to_string())?.port();
    let redirect_uri = format!("http://127.0.0.1:{port}");
    let state = random_url_token();
    let nonce = random_url_token();
    let verifier = random_url_token();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));

    let mut authorize_url = Url::parse(GOOGLE_AUTH_ENDPOINT).expect("constant Google OAuth URL");
    authorize_url.query_pairs_mut()
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", &redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", "openid email profile")
        .append_pair("state", &state)
        .append_pair("nonce", &nonce)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("prompt", "select_account");

    open_system_browser(authorize_url.as_str())?;
    let authorization_code = receive_authorization_code(&listener, &state)?;

    let response = Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|error| format!("Could not initialize secure Google token exchange: {error}"))?
        .post(GOOGLE_TOKEN_ENDPOINT)
        .form(&[
            ("client_id", client_id),
            ("code", authorization_code.as_str()),
            ("code_verifier", verifier.as_str()),
            ("grant_type", "authorization_code"),
            ("redirect_uri", redirect_uri.as_str()),
        ])
        .send()
        .map_err(|error| format!("Google token exchange failed: {error}"))?;

    let status = response.status();
    let payload: Value = response.json()
        .map_err(|error| format!("Google returned an unreadable token response: {error}"))?;
    if !status.is_success() {
        let reason = payload.get("error_description").and_then(Value::as_str)
            .or_else(|| payload.get("error").and_then(Value::as_str))
            .unwrap_or("unknown OAuth error");
        return Err(format!("Google token exchange was rejected: {reason}"));
    }
    let id_token = payload.get("id_token").and_then(Value::as_str)
        .ok_or("Google did not return an OpenID Connect ID token")?;
    validate_id_token_nonce(id_token, &nonce)?;
    Ok(id_token.to_owned())
}

#[tauri::command]
async fn google_desktop_sign_in(client_id: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || google_desktop_sign_in(&client_id))
        .await
        .map_err(|error| format!("Google sign-in task failed: {error}"))?
}

#[cfg(test)]
mod cache_key_tests {
    use super::{is_valid_cache_key, random_url_token};

    #[test]
    fn accepts_only_256_bit_hex_keys() {
        assert!(is_valid_cache_key(&"ab".repeat(32)));
        assert!(!is_valid_cache_key(&"ab".repeat(31)));
        assert!(!is_valid_cache_key(&"xz".repeat(32)));
    }

    #[test]
    fn creates_url_safe_random_oauth_values() {
        let value = random_url_token();
        assert_eq!(value.len(), 43);
        assert!(value.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'));
    }
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            get_or_create_query_cache_key,
            google_desktop_sign_in
        ])
        .run(tauri::generate_context!())
        .expect("failed to initialize Future desktop");
}
