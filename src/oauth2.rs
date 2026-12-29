use std::fmt;

use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::DiscordError;
use crate::http::RouteId;
use crate::model::ApplicationIntegrationType;
use crate::types::invalid_data_error;

const API_BASE: &str = "https://discord.com/api/v10";
const AUTHORIZE_BASE: &str = "https://discord.com/oauth2/authorize";

#[derive(Clone)]
/// Typed Discord API object for `OAuth2Client`.
pub struct OAuth2Client {
    client: Client,
    client_id: String,
    client_secret: Option<String>,
    #[cfg(test)]
    api_base: String,
    #[cfg(test)]
    authorize_base: String,
}

impl fmt::Debug for OAuth2Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuth2Client")
            .field("client_id", &self.client_id)
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| "[redacted]"),
            )
            .finish()
    }
}

impl OAuth2Client {
    /// Creates a `new` value.
    pub fn new(client_id: impl Into<String>, client_secret: impl Into<String>) -> Self {
        Self {
            client: Client::new(),
            client_id: client_id.into(),
            client_secret: Some(client_secret.into()),
            #[cfg(test)]
            api_base: API_BASE.to_string(),
            #[cfg(test)]
            authorize_base: AUTHORIZE_BASE.to_string(),
        }
    }

    /// Creates a `public_client` value.
    pub fn public_client(client_id: impl Into<String>) -> Self {
        Self {
            client: Client::new(),
            client_id: client_id.into(),
            client_secret: None,
            #[cfg(test)]
            api_base: API_BASE.to_string(),
            #[cfg(test)]
            authorize_base: AUTHORIZE_BASE.to_string(),
        }
    }

    #[cfg(test)]
    pub(crate) fn new_with_base_url(
        client_id: impl Into<String>,
        client_secret: Option<String>,
        api_base: impl Into<String>,
        authorize_base: impl Into<String>,
    ) -> Self {
        Self {
            client: Client::new(),
            client_id: client_id.into(),
            client_secret,
            api_base: api_base.into(),
            authorize_base: authorize_base.into(),
        }
    }

    pub fn authorization_url(
        &self,
        request: OAuth2AuthorizationRequest,
    ) -> Result<String, DiscordError> {
        request.validate()?;
        let scopes = request
            .scopes
            .iter()
            .map(OAuth2Scope::as_str)
            .collect::<Vec<_>>()
            .join(" ");

        let mut pairs = vec![
            ("client_id", self.client_id.as_str()),
            ("redirect_uri", request.redirect_uri.as_str()),
            ("response_type", request.response_type.as_str()),
            ("scope", scopes.as_str()),
        ];
        if let Some(state) = request.state.as_deref() {
            pairs.push(("state", state));
        }
        if let Some(prompt) = request.prompt.as_deref() {
            pairs.push(("prompt", prompt));
        }
        if let Some(challenge) = request.code_challenge.as_deref() {
            pairs.push(("code_challenge", challenge));
            pairs.push(("code_challenge_method", "S256"));
        }
        let mut url = self.authorize_base().to_string();
        url.push('?');
        url.push_str(&encode_form_pairs(&pairs));
        if let Some(integration_type) = request.integration_type {
            url.push('&');
            url.push_str("integration_type=");
            url.push_str(&integration_type.get().to_string());
        }
        Ok(url)
    }

    pub async fn exchange_code(
        &self,
        request: OAuth2CodeExchange,
    ) -> Result<OAuth2TokenResponse, DiscordError> {
        request.validate()?;
        let mut form = vec![
            ("grant_type", "authorization_code".to_string()),
            ("code", request.code),
            ("redirect_uri", request.redirect_uri),
            ("client_id", self.client_id.clone()),
        ];
        if let Some(client_secret) = &self.client_secret {
            form.push(("client_secret", client_secret.clone()));
        }
        if let Some(verifier) = &request.code_verifier {
            form.push(("code_verifier", verifier.as_str().to_string()));
        }
        self.send_token_request(&form).await
    }

    pub async fn refresh_token(
        &self,
        request: OAuth2RefreshToken,
    ) -> Result<OAuth2TokenResponse, DiscordError> {
        request.validate()?;
        let mut form = vec![
            ("grant_type", "refresh_token".to_string()),
            ("refresh_token", request.refresh_token),
            ("client_id", self.client_id.clone()),
        ];
        if let Some(client_secret) = &self.client_secret {
            form.push(("client_secret", client_secret.clone()));
        }
        self.send_token_request(&form).await
    }

    /// Revokes an access or refresh token via `POST /oauth2/token/revoke`,
    /// invalidating the user's grant.
    pub async fn revoke_token(
        &self,
        token: impl Into<String>,
        token_type_hint: Option<&str>,
    ) -> Result<(), DiscordError> {
        let token = token.into();
        if token.trim().is_empty() {
            return Err(DiscordError::model("token must not be empty"));
        }
        let mut form = vec![("token", token), ("client_id", self.client_id.clone())];
        if let Some(hint) = token_type_hint {
            form.push(("token_type_hint", hint.to_string()));
        }
        if let Some(client_secret) = &self.client_secret {
            form.push(("client_secret", client_secret.clone()));
        }
        let response = self
            .client
            .post(format!(
                "{}{}",
                self.api_base(),
                RouteId::OAuth2TokenRevocation.template()
            ))
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(encode_owned_form_pairs(&form))
            .send()
            .await
            .map_err(DiscordError::from)?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(DiscordError::api(status.as_u16(), None, body));
        }
        Ok(())
    }

    async fn send_token_request(
        &self,
        form: &[(&str, String)],
    ) -> Result<OAuth2TokenResponse, DiscordError> {
        let response = self
            .client
            .post(format!(
                "{}{}",
                self.api_base(),
                RouteId::OAuth2TokenExchange.template()
            ))
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(encode_owned_form_pairs(form))
            .send()
            .await?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(format!("Discord OAuth2 token request failed ({status}): {body}").into());
        }
        Ok(response.json::<OAuth2TokenResponse>().await?)
    }

    #[cfg(test)]
    fn api_base(&self) -> &str {
        &self.api_base
    }

    #[cfg(not(test))]
    fn api_base(&self) -> &str {
        API_BASE
    }

    #[cfg(test)]
    fn authorize_base(&self) -> &str {
        &self.authorize_base
    }

    #[cfg(not(test))]
    fn authorize_base(&self) -> &str {
        AUTHORIZE_BASE
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// Typed Discord API object for `OAuth2AuthorizationRequest`.
pub struct OAuth2AuthorizationRequest {
    pub redirect_uri: String,
    pub scopes: Vec<OAuth2Scope>,
    pub response_type: String,
    pub state: Option<String>,
    pub prompt: Option<String>,
    pub integration_type: Option<ApplicationIntegrationType>,
    /// PKCE `code_challenge` (S256), set with [`Self::pkce`].
    pub code_challenge: Option<String>,
}

impl OAuth2AuthorizationRequest {
    /// Creates a `code` value.
    pub fn code(
        redirect_uri: impl Into<String>,
        scopes: impl IntoIterator<Item = OAuth2Scope>,
    ) -> Self {
        Self {
            redirect_uri: redirect_uri.into(),
            scopes: scopes.into_iter().collect(),
            response_type: "code".to_string(),
            state: None,
            prompt: None,
            integration_type: None,
            code_challenge: None,
        }
    }

    pub fn state(mut self, state: impl Into<String>) -> Self {
        self.state = Some(state.into());
        self
    }

    pub fn prompt(mut self, prompt: impl Into<String>) -> Self {
        self.prompt = Some(prompt.into());
        self
    }

    pub fn integration_type(mut self, integration_type: ApplicationIntegrationType) -> Self {
        self.integration_type = Some(integration_type);
        self
    }

    /// Adds PKCE (RFC 7636, S256 only, as Discord requires): the URL carries
    /// the verifier's challenge; keep the verifier and pass it to
    /// [`OAuth2CodeExchange::code_verifier`] when exchanging the code. With
    /// PKCE a public client needs no client secret.
    pub fn pkce(mut self, verifier: &PkceVerifier) -> Self {
        self.code_challenge = Some(verifier.challenge());
        self
    }

    fn validate(&self) -> Result<(), DiscordError> {
        if self.redirect_uri.trim().is_empty() {
            return Err(invalid_data_error("redirect_uri must not be empty"));
        }
        if self.scopes.is_empty() {
            return Err(invalid_data_error("at least one OAuth2 scope is required"));
        }
        Ok(())
    }
}

/// A PKCE code verifier (RFC 7636 section 4.1): 43 to 128 characters from
/// the unreserved set. Generate it from a CSPRNG (32 random bytes,
/// base64url-encoded, is the usual choice) and keep it secret until the
/// code exchange; `Debug` redacts it.
#[derive(Clone, PartialEq, Eq)]
pub struct PkceVerifier(String);

impl PkceVerifier {
    pub fn new(verifier: impl Into<String>) -> Result<Self, DiscordError> {
        let verifier = verifier.into();
        let valid = (43..=128).contains(&verifier.len())
            && verifier
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'));
        if !valid {
            return Err(invalid_data_error(
                "code_verifier must be 43 to 128 unreserved characters",
            ));
        }
        Ok(Self(verifier))
    }

    /// The S256 `code_challenge`: base64url without padding of the
    /// verifier's SHA-256.
    pub fn challenge(&self) -> String {
        base64url(&Sha256::digest(self.0.as_bytes()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PkceVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("PkceVerifier").field(&"[redacted]").finish()
    }
}

fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for shift in [18, 12, 6, 0] {
            if shift == 0 && chunk.len() < 3 || shift == 6 && chunk.len() < 2 {
                break;
            }
            #[allow(clippy::as_conversions, reason = "6-bit index into a 64-byte alphabet")]
            out.push(char::from(ALPHABET[((n >> shift) & 63) as usize]));
        }
    }
    out
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(transparent)]
/// Typed Discord API object for `OAuth2Scope`.
pub struct OAuth2Scope(String);

impl OAuth2Scope {
    /// Creates a `new` value.
    pub fn new(scope: impl Into<String>) -> Self {
        Self(scope.into())
    }

    /// Creates a `identify` value.
    pub fn identify() -> Self {
        Self::new("identify")
    }

    /// Creates a `email` value.
    pub fn email() -> Self {
        Self::new("email")
    }

    /// Creates a `guilds` value.
    pub fn guilds() -> Self {
        Self::new("guilds")
    }

    /// Creates a `guilds_join` value.
    pub fn guilds_join() -> Self {
        Self::new("guilds.join")
    }

    /// Creates a `applications_commands_update` value.
    pub fn applications_commands_update() -> Self {
        Self::new("applications.commands.update")
    }

    /// Creates a `role_connections_write` value.
    pub fn role_connections_write() -> Self {
        Self::new("role_connections.write")
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, PartialEq, Eq)]
/// Typed Discord API object for `OAuth2CodeExchange`.
pub struct OAuth2CodeExchange {
    pub code: String,
    pub redirect_uri: String,
    pub code_verifier: Option<PkceVerifier>,
}

impl OAuth2CodeExchange {
    /// Creates a `new` value.
    pub fn new(code: impl Into<String>, redirect_uri: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            redirect_uri: redirect_uri.into(),
            code_verifier: None,
        }
    }

    /// Sends the PKCE verifier whose challenge was in the authorization URL.
    pub fn code_verifier(mut self, verifier: PkceVerifier) -> Self {
        self.code_verifier = Some(verifier);
        self
    }

    fn validate(&self) -> Result<(), DiscordError> {
        if self.code.trim().is_empty() {
            return Err(invalid_data_error("code must not be empty"));
        }
        if self.redirect_uri.trim().is_empty() {
            return Err(invalid_data_error("redirect_uri must not be empty"));
        }
        Ok(())
    }
}

impl fmt::Debug for OAuth2CodeExchange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuth2CodeExchange")
            .field("code", &"[redacted]")
            .field("redirect_uri", &self.redirect_uri)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
/// Typed Discord API object for `OAuth2RefreshToken`.
pub struct OAuth2RefreshToken {
    pub refresh_token: String,
}

impl fmt::Debug for OAuth2RefreshToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuth2RefreshToken")
            .field("refresh_token", &"[redacted]")
            .finish()
    }
}

impl OAuth2RefreshToken {
    /// Creates a `new` value.
    pub fn new(refresh_token: impl Into<String>) -> Self {
        Self {
            refresh_token: refresh_token.into(),
        }
    }

    fn validate(&self) -> Result<(), DiscordError> {
        if self.refresh_token.trim().is_empty() {
            return Err(invalid_data_error("refresh_token must not be empty"));
        }
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
/// Typed Discord API object for `OAuth2TokenResponse`.
pub struct OAuth2TokenResponse {
    pub access_token: String,
    pub token_type: String,
    pub expires_in: u64,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
}

impl fmt::Debug for OAuth2TokenResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuth2TokenResponse")
            .field("access_token", &"[redacted]")
            .field("token_type", &self.token_type)
            .field("expires_in", &self.expires_in)
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[redacted]"),
            )
            .field("scope", &self.scope)
            .finish()
    }
}

fn encode_form_pairs(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(key, value)| format!("{}={}", percent_encode(key), percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

fn encode_owned_form_pairs(pairs: &[(&str, String)]) -> String {
    pairs
        .iter()
        .map(|(key, value)| format!("{}={}", percent_encode(key), percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

fn percent_encode(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                encoded.push(char::from(byte))
            }
            b' ' => encoded.push('+'),
            byte => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::{
        OAuth2AuthorizationRequest, OAuth2Client, OAuth2CodeExchange, OAuth2RefreshToken,
        OAuth2Scope, OAuth2TokenResponse, PkceVerifier,
    };
    use crate::model::ApplicationIntegrationType;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn authorization_url_encodes_scope_state_and_prompt() {
        let client = OAuth2Client::new_with_base_url(
            "123",
            Some("secret".to_string()),
            "http://127.0.0.1/api",
            "https://discord.com/oauth2/authorize",
        );
        let url = client
            .authorization_url(
                OAuth2AuthorizationRequest::code(
                    "https://app.example/callback",
                    [OAuth2Scope::identify(), OAuth2Scope::guilds_join()],
                )
                .state("state with space")
                .prompt("consent")
                .integration_type(ApplicationIntegrationType::USER_INSTALL),
            )
            .unwrap();

        assert!(url.contains("client_id=123"));
        assert!(url.contains("redirect_uri=https%3A%2F%2Fapp.example%2Fcallback"));
        assert!(url.contains("scope=identify+guilds.join"));
        assert!(url.contains("state=state+with+space"));
        assert!(url.contains("prompt=consent"));
        assert!(url.contains("integration_type=1"));
    }

    #[test]
    fn pkce_challenge_matches_rfc7636_vector_and_url_carries_it() {
        // RFC 7636 Appendix B.
        let verifier = PkceVerifier::new("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk").unwrap();
        assert_eq!(
            verifier.challenge(),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert!(!format!("{verifier:?}").contains("dBjftJeZ"));

        let client = OAuth2Client::public_client("123");
        let url = client
            .authorization_url(
                OAuth2AuthorizationRequest::code(
                    "https://app.example/callback",
                    [OAuth2Scope::identify()],
                )
                .pkce(&verifier),
            )
            .unwrap();
        assert!(url.contains("code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(!url.contains(verifier.as_str()));
    }

    #[test]
    fn pkce_verifier_rejects_short_long_and_reserved_characters() {
        assert!(PkceVerifier::new("a".repeat(42)).is_err());
        assert!(PkceVerifier::new("a".repeat(129)).is_err());
        assert!(PkceVerifier::new(format!("{}+", "a".repeat(42))).is_err());
        assert!(PkceVerifier::new("a".repeat(43)).is_ok());
        assert!(PkceVerifier::new("a".repeat(128)).is_ok());
    }

    #[test]
    fn authorization_url_rejects_missing_scope() {
        let client = OAuth2Client::public_client("123");
        let error = client
            .authorization_url(OAuth2AuthorizationRequest::code(
                "https://app.example/callback",
                [],
            ))
            .unwrap_err();

        assert!(error.to_string().contains("at least one OAuth2 scope"));
    }

    #[test]
    fn authorization_url_rejects_blank_redirect_and_scope_helpers_are_stable() {
        let client = OAuth2Client::public_client("123");
        let error = client
            .authorization_url(OAuth2AuthorizationRequest::code(
                "   ",
                [OAuth2Scope::identify()],
            ))
            .unwrap_err();
        assert!(error.to_string().contains("redirect_uri must not be empty"));

        let scopes = [
            OAuth2Scope::email(),
            OAuth2Scope::guilds(),
            OAuth2Scope::applications_commands_update(),
            OAuth2Scope::role_connections_write(),
        ];
        assert_eq!(
            scopes.map(|scope| scope.as_str().to_string()),
            [
                "email".to_string(),
                "guilds".to_string(),
                "applications.commands.update".to_string(),
                "role_connections.write".to_string(),
            ]
        );
    }

    #[tokio::test]
    async fn token_exchange_sends_form_without_bot_authorization() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buffer = vec![0_u8; 4096];
            let received = stream.read(&mut buffer).await.unwrap();
            let request = String::from_utf8_lossy(&buffer[..received]);

            assert!(request.starts_with("POST /oauth2/token HTTP/1.1"));
            assert!(request.contains("content-type: application/x-www-form-urlencoded"));
            assert!(!request.to_ascii_lowercase().contains("authorization: bot"));
            assert!(request.contains(
                "grant_type=authorization_code&code=abc&redirect_uri=https%3A%2F%2Fapp.example%2Fcallback&client_id=123&client_secret=secret"
            ));

            let body = r#"{"access_token":"access","token_type":"Bearer","expires_in":3600,"refresh_token":"refresh","scope":"identify"}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).await.unwrap();
        });

        let client = OAuth2Client::new_with_base_url(
            "123",
            Some("secret".to_string()),
            format!("http://127.0.0.1:{port}"),
            "https://discord.com/oauth2/authorize",
        );
        let token = client
            .exchange_code(
                OAuth2CodeExchange::new("abc", "https://app.example/callback").code_verifier(
                    PkceVerifier::new("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk").unwrap(),
                ),
            )
            .await
            .unwrap();

        assert_eq!(token.access_token, "access");
        assert_eq!(token.refresh_token.as_deref(), Some("refresh"));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn refresh_token_sends_form_and_surfaces_error_bodies() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buffer = vec![0_u8; 4096];
            let received = stream.read(&mut buffer).await.unwrap();
            let request = String::from_utf8_lossy(&buffer[..received]);

            assert!(request.starts_with("POST /oauth2/token HTTP/1.1"));
            assert!(request
                .contains("grant_type=refresh_token&refresh_token=refresh+token&client_id=123"));

            let body = r#"{"error":"invalid_grant"}"#;
            let response = format!(
                "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).await.unwrap();
        });

        let client = OAuth2Client::new_with_base_url(
            "123",
            None,
            format!("http://127.0.0.1:{port}"),
            "https://discord.com/oauth2/authorize",
        );
        let error = client
            .refresh_token(OAuth2RefreshToken::new("refresh token"))
            .await
            .unwrap_err();

        assert!(error.to_string().contains("400 Bad Request"));
        assert!(error.to_string().contains("invalid_grant"));
        server.await.unwrap();
    }

    #[test]
    fn token_requests_validate_required_fields() {
        assert!(OAuth2CodeExchange::new("", "https://app.example/callback")
            .validate()
            .unwrap_err()
            .to_string()
            .contains("code must not be empty"));
        assert!(OAuth2CodeExchange::new("abc", "")
            .validate()
            .unwrap_err()
            .to_string()
            .contains("redirect_uri must not be empty"));
        assert!(OAuth2RefreshToken::new("")
            .validate()
            .unwrap_err()
            .to_string()
            .contains("refresh_token must not be empty"));
    }

    #[test]
    fn oauth2_debug_redacts_credentials() {
        let client = OAuth2Client::new("client-id", "SECRET_CLIENT_SENTINEL");
        let code = OAuth2CodeExchange::new("SECRET_CODE_SENTINEL", "https://app.example/callback");
        let refresh = OAuth2RefreshToken::new("SECRET_REFRESH_SENTINEL");
        let token = OAuth2TokenResponse {
            access_token: "SECRET_ACCESS_SENTINEL".to_string(),
            token_type: "Bearer".to_string(),
            expires_in: 3600,
            refresh_token: Some("SECRET_RESPONSE_REFRESH_SENTINEL".to_string()),
            scope: Some("identify".to_string()),
        };

        let debug = format!("{client:?}\n{code:?}\n{refresh:?}\n{token:?}");
        assert!(debug.contains("[redacted]"));
        assert!(debug.contains("client-id"));
        assert!(debug.contains("https://app.example/callback"));
        assert!(!debug.contains("SECRET_CLIENT_SENTINEL"));
        assert!(!debug.contains("SECRET_CODE_SENTINEL"));
        assert!(!debug.contains("SECRET_REFRESH_SENTINEL"));
        assert!(!debug.contains("SECRET_ACCESS_SENTINEL"));
        assert!(!debug.contains("SECRET_RESPONSE_REFRESH_SENTINEL"));
    }
}
