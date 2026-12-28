use super::*;
use tokio::time::{sleep, timeout_at};

const SCOPE: &str = "https://ossrdbms-aad.database.windows.net/.default";

#[derive(Deserialize)]
struct DeviceResponse {
    device_code: String,
    user_code: String,
    expires_in: u64,
    interval: Option<u64>,
}

pub(crate) struct DeviceCode {
    secret: Zeroizing<String>,
    prompt: Prompt,
    deadline: Instant,
    interval: Duration,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Prompt {
    user_code: String,
    expires_in: u64,
}

impl DeviceCode {
    pub(crate) fn prompt(&self) -> Prompt {
        self.prompt.clone()
    }
}

fn expired() -> AppError {
    AppError::new(
        "entra_expired",
        "This sign-in code expired. Start sign-in again.",
        true,
    )
}

impl EntraClient {
    async fn begin(&self, config: &EntraConfig, remember: bool) -> Result<DeviceCode, AppError> {
        let client_id = config.client_id.to_string();
        let scope = if remember { REMEMBER_SCOPE } else { SCOPE };
        let body: DeviceResponse = match self
            .post(
                config.tenant_id,
                "devicecode",
                &[("client_id", &client_id), ("scope", scope)],
            )
            .await?
        {
            Reply::Success(body) => body,
            Reply::Rejected(_) => {
                return Err(AppError::new(
                    "entra_registration",
                    "Microsoft Entra rejected this application or tenant. Check the public client registration and permissions.",
                    true,
                ));
            }
            Reply::SlowDown => return Err(network_error()),
        };
        let secret = Zeroizing::new(body.device_code);
        if !secret_valid(&secret)
            || body.expires_in == 0
            || !matches!(body.user_code.len(), 4..=32)
            || !body
                .user_code
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(response_error());
        }
        let expires_in = body.expires_in.min(900);
        Ok(DeviceCode {
            secret,
            prompt: Prompt {
                user_code: body.user_code,
                expires_in,
            },
            deadline: Instant::now() + Duration::from_secs(expires_in),
            interval: Duration::from_secs(body.interval.unwrap_or(5).clamp(1, 900)),
        })
    }

    async fn poll(
        &self,
        config: &EntraConfig,
        code: DeviceCode,
        remember: bool,
    ) -> Result<Tokens, AppError> {
        let client_id = config.client_id.to_string();
        timeout_at(code.deadline, async {
            let mut interval = code.interval;
            loop {
                sleep(interval).await;
                let reply = self.post(config.tenant_id, "token", &[
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                    ("client_id", &client_id), ("device_code", &code.secret),
                ]).await;
                match reply {
                    Ok(Reply::Success(response)) => return Tokens::from_response(response, remember),
                    Ok(Reply::Rejected(error)) => match error.as_str() {
                        "authorization_pending" => {}
                        "slow_down" => interval += Duration::from_secs(5),
                        "expired_token" | "bad_verification_code" => return Err(expired()),
                        "authorization_declined" | "access_denied" => return Err(AppError::new(
                            "entra_declined", "Microsoft Entra sign-in was declined or blocked by policy.", true)),
                        _ => return Err(AppError::new("entra_rejected", "Microsoft Entra could not finish signing in. Check the application and tenant policy.", true)),
                    },
                    Ok(Reply::SlowDown) => interval += Duration::from_secs(5),
                    Err(error) if error.code == "entra_network" => interval *= 2,
                    Err(error) => return Err(error),
                }
                interval = interval.min(Duration::from_secs(900));
            }
        }).await.map_err(|_| expired())?
    }
}

#[cfg(feature = "desktop")]
pub(crate) async fn begin(config: &EntraConfig, remember: bool) -> Result<DeviceCode, AppError> {
    client()?.begin(config, remember).await
}

#[cfg(feature = "desktop")]
pub(crate) async fn poll(
    config: &EntraConfig,
    code: DeviceCode,
    remember: bool,
) -> Result<Tokens, AppError> {
    client()?.poll(config, code, remember).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
        task::JoinHandle,
    };

    async fn fake_authority(
        responses: Vec<(&'static str, &'static str)>,
    ) -> (EntraClient, JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let authority = format!("http://{}", listener.local_addr().unwrap());
        let log = tokio::spawn(async move {
            let mut requests = Vec::new();
            for (status, body) in responses {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                loop {
                    let mut chunk = [0; 1024];
                    let count = socket.read(&mut chunk).await.unwrap();
                    assert!(count > 0 && request.len() < 8192);
                    request.extend_from_slice(&chunk[..count]);
                    let Some(header) = request.windows(4).position(|item| item == b"\r\n\r\n")
                    else {
                        continue;
                    };
                    let length: usize = String::from_utf8_lossy(&request[..header])
                        .lines()
                        .filter_map(|line| line.split_once(':'))
                        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                        .unwrap()
                        .1
                        .trim()
                        .parse()
                        .unwrap();
                    if request.len() >= header + 4 + length {
                        break;
                    }
                }
                requests.push(String::from_utf8(request).unwrap());
                socket.write_all(format!("HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
            }
            requests
        });
        let http = http_builder()
            .unwrap()
            .no_proxy()
            .timeout(Duration::from_secs(4))
            .build()
            .unwrap();
        (EntraClient { http, authority }, log)
    }

    fn config() -> EntraConfig {
        EntraConfig {
            tenant_id: Uuid::new_v4(),
            client_id: Uuid::new_v4(),
        }
    }

    #[tokio::test]
    async fn polls_for_database_scope_and_handles_refresh_revocation_without_leaking_secrets() {
        let (client, log) = fake_authority(vec![
            ("200 OK", r#"{"user_code":"TEST-1234","device_code":"private-device-code","expires_in":20,"interval":1}"#),
            ("400 Bad Request", r#"{"error":"authorization_pending"}"#),
            ("200 OK", r#"{"access_token":"test-password","refresh_token":"test-refresh","expires_in":3600,"token_type":"Bearer"}"#),
            ("200 OK", r#"{"access_token":"renewed-access","refresh_token":"renewed-refresh","expires_in":3600,"token_type":"Bearer"}"#),
            ("400 Bad Request", r#"{"error":"invalid_grant","error_description":"renewed-refresh"}"#),
        ]).await;
        let config = config();
        let device = client.begin(&config, true).await.unwrap();
        assert_eq!(
            serde_json::to_value(device.prompt()).unwrap(),
            serde_json::json!({"userCode":"TEST-1234","expiresIn":20})
        );
        let tokens = client.poll(&config, device, true).await.unwrap();
        assert_eq!(&*tokens.access, "test-password");
        let renewed = client
            .refresh(&config, &tokens.refresh.unwrap())
            .await
            .unwrap();
        assert_eq!(&*renewed.access, "renewed-access");
        let error = client
            .refresh(&config, &renewed.refresh.unwrap())
            .await
            .err()
            .unwrap();
        assert_eq!(error.code, "entra_sign_in");
        assert!(!error.message.contains("renewed-refresh"));
        let requests = log.await.unwrap();
        assert!(requests[0].starts_with(&format!(
            "POST /{}/oauth2/v2.0/devicecode",
            config.tenant_id
        )));
        assert!(
            requests[0].contains("ossrdbms-aad.database.windows.net")
                && requests[0].contains("offline_access")
        );
        assert!(requests[1].contains("device_code=private-device-code"));
        assert!(requests[3].contains("refresh_token=test-refresh"));
        assert!(requests[4].contains("refresh_token=renewed-refresh"));
        assert!(
            requests
                .iter()
                .all(|request| !request.contains("client_secret"))
        );
    }

    #[tokio::test]
    async fn session_only_code_expires_without_requesting_offline_access() {
        let (client, log) = fake_authority(vec![(
            "200 OK",
            r#"{"user_code":"TEST-1234","device_code":"private-code","expires_in":1,"interval":5}"#,
        )])
        .await;
        let config = config();
        let device = client.begin(&config, false).await.unwrap();
        assert_eq!(
            client
                .poll(&config, device, false)
                .await
                .err()
                .unwrap()
                .code,
            "entra_expired"
        );
        assert!(!log.await.unwrap()[0].contains("offline_access"));
    }
}
