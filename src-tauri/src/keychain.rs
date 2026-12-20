use keyring::Entry;
use reqwest;

const SERVICE_NAME: &str = "com.shotsense.app";
const KEY_NAME: &str = "anthropic-api-key";

fn get_entry() -> Result<Entry, String> {
    Entry::new(SERVICE_NAME, KEY_NAME).map_err(|e| e.to_string())
}

/// `SHOTSENSE_SIMULATE=keychain` in debug builds: the next read or write of
/// the key fails like a locked keychain. `has_api_key` is left out, so the
/// failure lands on the request (or Save/Delete in Settings) under test.
fn simulated_failure() -> Result<(), keyring::Error> {
    #[cfg(debug_assertions)]
    if crate::simulate::take(crate::simulate::Simulation::Keychain) {
        return Err(keyring::Error::NoStorageAccess(
            "simulated by SHOTSENSE_SIMULATE=keychain".into(),
        ));
    }
    Ok(())
}

/// Reads the stored key, keeping the keyring error so callers can tell a
/// missing entry from a keychain failure.
pub fn read_api_key() -> Result<String, keyring::Error> {
    simulated_failure()?;
    Entry::new(SERVICE_NAME, KEY_NAME)?.get_password()
}

/// Internal helper (non-command) with a display-ready error.
pub fn get_api_key_internal() -> Result<String, String> {
    read_api_key().map_err(|e| match e {
        keyring::Error::NoEntry => "No API key configured. Open Settings to add your key.".to_string(),
        _ => e.to_string(),
    })
}

#[tauri::command]
pub async fn set_api_key(key: String) -> Result<(), String> {
    simulated_failure().map_err(|e| e.to_string())?;
    let entry = get_entry()?;
    entry.set_password(&key).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn test_api_key() -> Result<bool, String> {
    let key = get_api_key_internal()?;

    let client = reqwest::Client::new();
    let response = client
        .post("https://api.anthropic.com/v1/messages")
        .header("x-api-key", &key)
        .header("anthropic-version", "2023-06-01")
        .header("content-type", "application/json")
        .body(r#"{"model":"claude-haiku-4-5","max_tokens":1,"messages":[{"role":"user","content":"Hi"}]}"#)
        .send()
        .await
        .map_err(|e| format!("Network error: {}", e))?;

    // Only auth failures mean the key is bad. Other errors (retired model,
    // overload, ...) must surface as errors, not as "key invalid".
    let status = response.status().as_u16();
    match status {
        200 | 429 => Ok(true),
        401 | 403 => Ok(false),
        _ => {
            let body = response.text().await.unwrap_or_default();
            Err(format!("Key test failed (HTTP {}): {}", status, body))
        }
    }
}

#[tauri::command]
pub async fn has_api_key() -> Result<bool, String> {
    let entry = get_entry()?;
    match entry.get_password() {
        Ok(_) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}

#[tauri::command]
pub async fn delete_api_key() -> Result<(), String> {
    simulated_failure().map_err(|e| e.to_string())?;
    let entry = get_entry()?;
    entry.delete_credential().map_err(|e| e.to_string())
}
