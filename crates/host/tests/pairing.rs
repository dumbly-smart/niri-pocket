//! Real QUIC connections between the app's client code and the host's server.

use std::{net::SocketAddr, path::PathBuf, sync::Arc};

use niri_pocket::{
    server::{PairingNews, Server},
    store::{Config, Devices},
};
use niri_pocket_client::{ClientError, Host, Session, pair};
use niri_pocket_proto::identity::Identity;

struct Fixture {
    server: Arc<Server>,
    address: SocketAddr,
    dir: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("niri-pocket-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let devices = Devices::load(&dir.join("devices.json")).unwrap();
        let config = Config { port: 0, name: Some("desk".into()), ..Config::default() };
        let server = Server::bind(&Identity::generate().unwrap(), devices, config).unwrap();
        tokio::spawn(server.clone().run());
        let address = ([127, 0, 0, 1], server.port()).into();
        Self { server, address, dir }
    }

    async fn pair(&self, phone: &Identity, code: &str) -> Result<Host, ClientError> {
        pair(phone, &[self.address], code, "pixel").await
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn other(code: &str) -> String {
    format!("{:06}", (code.parse::<u32>().unwrap() + 1) % 1_000_000)
}

#[tokio::test]
async fn pairing_works_once_per_code() {
    let f = Fixture::new("once");
    let phone = Identity::generate().unwrap();
    assert!(matches!(f.pair(&phone, "123456").await, Err(ClientError::NotPairing)));

    let (code, _, mut news) = f.server.offer_pairing();
    let host = f.pair(&phone, &code).await.unwrap();
    assert_eq!(host.name, "desk");
    assert_eq!(news.recv().await, Some(PairingNews::Paired("pixel".into())));
    assert_eq!(f.server.devices().len(), 1);

    let second = Identity::generate().unwrap();
    assert!(matches!(f.pair(&second, &code).await, Err(ClientError::NotPairing)));
}

#[tokio::test]
async fn guessing_kills_the_code() {
    let f = Fixture::new("guess");
    let phone = Identity::generate().unwrap();
    let (code, _, mut news) = f.server.offer_pairing();
    for left in [2, 1, 0] {
        assert!(matches!(f.pair(&phone, &other(&code)).await, Err(ClientError::WrongCode)));
        assert_eq!(news.recv().await, Some(PairingNews::WrongCode { attempts_left: left }));
    }
    assert!(matches!(f.pair(&phone, &code).await, Err(ClientError::NotPairing)));
    assert!(f.server.devices().is_empty());
}

#[tokio::test]
async fn unknown_phones_and_impostor_hosts_are_refused() {
    let f = Fixture::new("refuse");
    let phone = Identity::generate().unwrap();
    let (code, _, _news) = f.server.offer_pairing();
    let host = f.pair(&phone, &code).await.unwrap();

    let stranger = Identity::generate().unwrap();
    let refused = Session::connect(&stranger, &host, |_| {}).await;
    assert!(matches!(refused, Err(ClientError::NotPaired)));

    let impostor = Fixture::new("impostor");
    let moved = Host { addresses: vec![impostor.address], ..host };
    let refused = Session::connect(&phone, &moved, |_| {}).await;
    assert!(matches!(refused, Err(ClientError::Unreachable)));
}
