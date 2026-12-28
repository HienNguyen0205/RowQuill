use rowquill::{
    postgres::connection::{ConnectCredentials, connect_with_credentials, profile_from_url},
    profiles::TlsOptions,
    ssh::{SshAuth, SshConfig, open_tunnel},
};
use russh::{
    Channel, Disconnect,
    keys::{Algorithm, PrivateKey},
    server,
};
use std::{sync::Arc, time::Duration};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::Mutex,
    task::{JoinHandle, JoinSet},
    time::timeout,
};

#[test]
fn saved_ssh_secret_is_scoped_to_the_endpoint_and_authentication() {
    use rowquill::{
        profiles::{CredentialChange, Profiles},
        secrets::MemorySecrets,
    };
    use zeroize::Zeroizing;
    let directory = tempfile::tempdir().unwrap();
    let profiles = Profiles::open(
        &directory.path().join("workspace.sqlite"),
        Arc::new(MemorySecrets::default()),
    )
    .unwrap();
    let (mut profile, _) = profile_from_url("postgres://fixture@localhost/postgres").unwrap();
    profile.ssh = Some(SshConfig {
        host: "one.example".into(),
        port: 22,
        user: "fixture".into(),
        known_hosts: directory.path().join("known_hosts"),
        auth: SshAuth::Password,
    });
    profiles
        .save_with_ssh(
            profile.clone(),
            CredentialChange::Keep,
            CredentialChange::Set {
                password: Zeroizing::new("test-only".into()),
                remember: true,
            },
        )
        .unwrap();
    assert!(profiles.ssh_password_for(&profile).unwrap().is_some());
    let mut changed = profile.clone();
    changed.ssh.as_mut().unwrap().host = "two.example".into();
    assert!(profiles.ssh_password_for(&changed).unwrap().is_none());
    profiles
        .save_with_ssh(
            changed.clone(),
            CredentialChange::Keep,
            CredentialChange::Keep,
        )
        .unwrap();
    assert!(profiles.ssh_password_for(&changed).unwrap().is_none());
    assert!(profiles.ssh_password_for(&profile).unwrap().is_none());
}

#[derive(Clone)]
struct Forwarder {
    pg_port: u16,
}

impl server::Handler for Forwarder {
    type Error = russh::Error;

    async fn auth_password(
        &mut self,
        user: &str,
        password: &str,
    ) -> Result<server::Auth, Self::Error> {
        Ok(if user == "fixture" && password == "fixture-only" {
            server::Auth::Accept
        } else {
            server::Auth::reject()
        })
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<server::Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: server::ChannelOpenHandle,
        _: &mut server::Session,
    ) -> Result<(), Self::Error> {
        if !["localhost", "127.0.0.1"].contains(&host) || port != u32::from(self.pg_port) {
            return Ok(());
        }
        let Ok(mut socket) = TcpStream::connect(("127.0.0.1", self.pg_port)).await else {
            return Ok(());
        };
        reply.accept().await;
        tokio::spawn(async move {
            let _ = tokio::io::copy_bidirectional(&mut socket, &mut channel.into_stream()).await;
        });
        Ok(())
    }
}

struct Fixture {
    port: u16,
    public_key: String,
    task: JoinHandle<()>,
    sessions: Arc<Mutex<Vec<server::Handle>>>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Fixture {
    async fn open(pg_port: u16) -> Self {
        let socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = socket.local_addr().unwrap().port();
        let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
        let public_key = key.public_key().to_openssh().unwrap();
        let mut config = server::Config::default();
        config.keys = vec![key];
        config.auth_rejection_time_initial = Some(Duration::ZERO);
        let config = Arc::new(config);
        let sessions = Arc::new(Mutex::new(Vec::new()));
        let peers = sessions.clone();
        let task = tokio::spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    incoming = socket.accept() => {
                        let Ok((stream, _)) = incoming else { break };
                        let (config, peers) = (config.clone(), peers.clone());
                        connections.spawn(async move {
                            if let Ok(session) = server::run_stream(config, stream, Forwarder { pg_port }).await {
                                peers.lock().await.push(session.handle());
                                let _ = session.await;
                            }
                        });
                    }
                    _ = connections.join_next(), if !connections.is_empty() => (),
                }
            }
        });
        Self {
            port,
            public_key,
            task,
            sessions,
        }
    }

    fn config(&self, key: &str) -> (tempfile::NamedTempFile, SshConfig) {
        let hosts = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(hosts.path(), format!("[127.0.0.1]:{} {key}\n", self.port)).unwrap();
        let config = SshConfig {
            host: "127.0.0.1".into(),
            port: self.port,
            user: "fixture".into(),
            known_hosts: hosts.path().into(),
            auth: SshAuth::Password,
        };
        (hosts, config)
    }
}

#[tokio::test]
async fn known_host_change_is_rejected() {
    let fixture = Fixture::open(5432).await;
    let other = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
    let (_file, config) = fixture.config(&other.public_key().to_openssh().unwrap());
    assert_eq!(
        open_tunnel(&config, Some("fixture-only"), Duration::from_secs(5))
            .await
            .err()
            .unwrap()
            .code,
        "ssh_host_key_changed"
    );
    let (_file, config) = fixture.config(&fixture.public_key);
    std::fs::write(
        &config.known_hosts,
        format!(
            "[127.0.0.1]:{} {}\n@revoked * {}\n",
            fixture.port, fixture.public_key, fixture.public_key
        ),
    )
    .unwrap();
    assert_eq!(
        open_tunnel(&config, Some("fixture-only"), Duration::from_secs(5))
            .await
            .err()
            .unwrap()
            .code,
        "ssh_host_key_changed"
    );
}

#[tokio::test]
async fn postgres_tls_uses_target_hostname_and_tunnel_loss_disconnects_existing_sessions() {
    let (mut profile, password) = profile_from_url(
        &std::env::var("ROWQUILL_TEST_PG_TLS_URL").expect("disposable TLS fixture"),
    )
    .unwrap();
    let ca_pem = std::fs::read_to_string(std::env::var("ROWQUILL_TEST_PG_CA").unwrap()).unwrap();
    let fixture = Fixture::open(profile.port).await;
    let (_file, config) = fixture.config(&fixture.public_key);
    profile.ssh = Some(config);
    profile.tls = TlsOptions::VerifyFull {
        ca_pem: Some(ca_pem),
    };
    let credentials = ConnectCredentials {
        database: password.as_deref().map(String::as_str),
        ssh: Some("fixture-only"),
        reuse_tunnel: false,
    };
    let connection = connect_with_credentials(&profile, credentials)
        .await
        .unwrap();
    assert_eq!(
        connection
            .client
            .query_one("SELECT 42", &[])
            .await
            .unwrap()
            .get::<_, i32>(0),
        42
    );
    profile.host = "127.0.0.1".into();
    assert_eq!(
        connect_with_credentials(&profile, credentials)
            .await
            .err()
            .unwrap()
            .code,
        "tls"
    );
    for session in fixture.sessions.lock().await.iter() {
        let _ = session
            .disconnect(
                Disconnect::ByApplication,
                "Fixture stopped".into(),
                "en".into(),
            )
            .await;
    }
    timeout(Duration::from_secs(3), async {
        while !connection.client.is_closed() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
}
