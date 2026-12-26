#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use qoin_vector_motion::{simulate, MotionConfig, ParticleInput, ParticleOutput};
use rand::{rngs::OsRng, RngCore};
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use tauri::Manager;
use url::Url;

// Keep the OAuth callback listener alive if the user closes the desktop window
// while Google is open in the system browser.
static GOOGLE_OAUTH_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

#[tauri::command]
fn simulate_vector_motion(
    particles: Vec<ParticleInput>,
    config: MotionConfig,
) -> Result<Vec<ParticleOutput>, String> {
    simulate(&particles, config).map_err(|error| format!("Vector motion rejected: {error:?}"))
}

#[derive(serde::Deserialize)]
struct GoogleTokenResponse {
    id_token: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

/// Runs the installed-app OAuth authorization-code flow. The browser is external to
/// the WebView; PKCE and a one-time state value bind the callback to this invocation.
#[tauri::command]
async fn google_oauth_sign_in(
    app: tauri::AppHandle,
    client_id: String,
    client_secret: String,
) -> Result<String, String> {
    GOOGLE_OAUTH_IN_PROGRESS.store(true, Ordering::SeqCst);
    let task_result = tauri::async_runtime::spawn_blocking(move || {
        google_oauth_sign_in_blocking(client_id, client_secret)
    })
    .await;
    GOOGLE_OAUTH_IN_PROGRESS.store(false, Ordering::SeqCst);

    // A close request during OAuth only hides the window. Restore it once the
    // loopback callback and Firebase credential hand-off can continue.
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.set_focus();
    }
    task_result.map_err(|error| format!("Google sign-in task failed: {error}"))?
}

fn google_oauth_sign_in_blocking(client_id: String, client_secret: String) -> Result<String, String> {
    if client_id.trim().is_empty() || !client_id.ends_with(".apps.googleusercontent.com") {
        return Err("Configure VITE_GOOGLE_DESKTOP_CLIENT_ID with a Google OAuth Desktop client ID.".into());
    }
    if client_secret.trim().is_empty() {
        return Err("Configure VITE_GOOGLE_DESKTOP_CLIENT_SECRET with the matching Google OAuth Desktop client secret.".into());
    }

    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|error| format!("Could not open the local OAuth callback: {error}"))?;
    listener.set_nonblocking(true)
        .map_err(|error| format!("Could not configure the OAuth callback: {error}"))?;
    let port = listener.local_addr().map_err(|error| error.to_string())?.port();
    let redirect_uri = format!("http://127.0.0.1:{port}");

    let mut verifier_bytes = [0u8; 32];
    let mut state_bytes = [0u8; 32];
    OsRng.fill_bytes(&mut verifier_bytes);
    OsRng.fill_bytes(&mut state_bytes);
    let verifier = URL_SAFE_NO_PAD.encode(verifier_bytes);
    let state = URL_SAFE_NO_PAD.encode(state_bytes);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));

    let mut authorize = Url::parse("https://accounts.google.com/o/oauth2/v2/auth")
        .map_err(|error| error.to_string())?;
    authorize.query_pairs_mut()
        .append_pair("client_id", client_id.trim())
        .append_pair("redirect_uri", &redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", "openid email profile")
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", &state)
        .append_pair("access_type", "online")
        .append_pair("prompt", "select_account");

    open::that(authorize.as_str())
        .map_err(|error| format!("Could not open the system browser for Google sign-in: {error}"))?;

    let started = Instant::now();
    let (mut stream, callback_url) = loop {
        if started.elapsed() > Duration::from_secs(180) {
            return Err("Google sign-in timed out. Please try again.".into());
        }
        match listener.accept() {
            Ok((stream, _)) => {
                if let Some(url) = read_callback_request(stream.try_clone().map_err(|e| e.to_string())?)? {
                    break (stream, url);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(error) => return Err(format!("OAuth callback failed: {error}")),
        }
    };

    let callback = Url::parse(&format!("http://127.0.0.1{callback_url}"))
        .map_err(|_| "Google returned an invalid OAuth callback.".to_string())?;
    let params: std::collections::HashMap<String, String> =
        callback.query_pairs().into_owned().collect();
    if params.get("state").map(String::as_str) != Some(state.as_str()) {
        write_browser_response(&mut stream, false);
        return Err("Google sign-in state validation failed. Please try again.".into());
    }
    if let Some(error) = params.get("error") {
        write_browser_response(&mut stream, false);
        return Err(format!("Google sign-in was not completed: {error}"));
    }
    let code = params.get("code")
        .ok_or_else(|| "Google did not return an authorization code.".to_string())?;

    let token_response = match ureq::post("https://oauth2.googleapis.com/token")
        .send_form(&[
            ("client_id", client_id.trim()),
            ("client_secret", client_secret.trim()),
            ("code", code.as_str()),
            ("code_verifier", verifier.as_str()),
            ("grant_type", "authorization_code"),
            ("redirect_uri", redirect_uri.as_str()),
        ]) {
        Ok(response) => match response.into_json::<GoogleTokenResponse>() {
            Ok(value) => value,
            Err(error) => {
                write_browser_response(&mut stream, false);
                return Err(format!("Google returned an unreadable token response: {error}"));
            }
        },
        Err(error) => {
            write_browser_response(&mut stream, false);
            return Err(format!("Google token exchange failed: {error}"));
        }
    };

    if let Some(error) = token_response.error {
        write_browser_response(&mut stream, false);
        return Err(format!("Google token exchange failed: {}",
            token_response.error_description.unwrap_or(error)));
    }
    let id_token = token_response.id_token
        .ok_or_else(|| "Google did not return an OpenID ID token.".to_string())?;
    write_browser_response(&mut stream, true);
    Ok(id_token)
}

fn read_callback_request(mut stream: TcpStream) -> Result<Option<String>, String> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
    let mut reader = BufReader::new(&mut stream);
    let mut request_line = String::new();
    reader.read_line(&mut request_line).map_err(|error| error.to_string())?;
    if request_line.is_empty() {
        return Ok(None);
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");
    if method != "GET" {
        return Ok(None);
    }
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).map_err(|error| error.to_string())? == 0
            || line == "\r\n" || line == "\n" {
            break;
        }
    }
    if !target.starts_with("/?") && target != "/" {
        return Ok(None);
    }
    Ok(Some(target.to_string()))
}

fn write_browser_response(stream: &mut TcpStream, success: bool) {
    let (title, message) = if success {
        ("Google authorization received", "Return to Qoin. The app is still completing your sign-in.")
    } else {
        ("Google authorization not completed", "Return to Qoin and try signing in again.")
    };
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title></head>\
         <body style=\"font-family:system-ui;background:#0b0e11;color:#eaecef;padding:4rem\">\
         <h2>{title}</h2><p>{message}</p></body></html>"
    );
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
        body.len(), body
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn main() {
    tauri::Builder::default()
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if GOOGLE_OAUTH_IN_PROGRESS.load(Ordering::SeqCst) {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            simulate_vector_motion,
            google_oauth_sign_in
        ])
        .run(tauri::generate_context!())
        .expect("failed to start Qoin desktop");
}
