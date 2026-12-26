//! `aivyx-gmail auth init`: the sign-in all Google tools share
//! ([`aivyx_google_oauth::sign_in`]), for Gmail.

use std::path::Path;
use std::time::Duration;

use aivyx_google_oauth::sign_in::{self, Service};
pub use aivyx_google_oauth::sign_in::{generate_state_token, InitError};

use crate::oauth::OAuthConfig;

pub async fn run_auth_init(
    config: &OAuthConfig,
    token_path: &Path,
    callback_timeout: Duration,
    state_token: &str,
) -> Result<(), InitError> {
    let service = Service { title: "Gmail", command: "aivyx-gmail" };
    sign_in::run_auth_init(service, config, token_path, callback_timeout, state_token).await
}
