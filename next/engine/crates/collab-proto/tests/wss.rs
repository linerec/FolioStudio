use folio_collab_proto::{
    device::DeviceKeys,
    handshake::{self, HostAuth, Invitation, ParticipantAuth},
    tls,
    transport::Transport,
    websocket::WebSocket,
};
use rustls::{
    RootCertStore,
    pki_types::{CertificateDer, PrivatePkcs8KeyDer, pem::PemObject},
};
use tokio::net::{TcpListener, TcpStream};

fn cert() -> CertificateDer<'static> {
    CertificateDer::from_pem_slice(include_bytes!("fixtures/loopback.pem")).unwrap()
}

#[test]
fn verified_relay_and_self_signed_private_host() {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            // PKCS#8 wrapping of the public test seed used to create loopback.pem.
            let mut der = vec![48, 46, 2, 1, 0, 48, 5, 6, 3, 43, 101, 112, 4, 34, 4, 32];
            der.extend([7; 32]);
            let acceptor =
                tls::listener(vec![cert()], PrivatePkcs8KeyDer::from(der).into()).unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let uri = format!("wss://{addr}/collab");
            let mut roots = RootCertStore::empty();
            roots.add(cert()).unwrap();
            let config = tls::trusted(roots).unwrap();
            let invite = Invitation {
                space: [3; 16],
                person: [4; 16],
            };
            let host = DeviceKeys::restore(&[1; 32], &[2; 32]).unwrap();
            let pin = host.pin();
            let peer = DeviceKeys::restore(&[3; 32], &[4; 32]).unwrap();
            let peer_pin = peer.pin();
            let server = tokio::spawn(async move {
                let (s, _) = listener.accept().await.unwrap();
                assert!(acceptor.accept(s).await.is_err());
                for private in [false, true] {
                    let (s, _) = listener.accept().await.unwrap();
                    let mut ws = WebSocket::accept(acceptor.accept(s).await.unwrap())
                        .await
                        .unwrap();
                    if private {
                        let mut auth =
                            handshake::host(&mut ws, &host, invite, HostAuth::Pinned(peer_pin))
                                .await
                                .unwrap();
                        assert_eq!(
                            auth.session
                                .open(&ws.receive().await.unwrap().unwrap())
                                .unwrap(),
                            b"document"
                        );
                    } else {
                        let b = ws.receive().await.unwrap().unwrap();
                        ws.send(b).await.unwrap();
                    }
                }
            });
            let s = TcpStream::connect(addr).await.unwrap();
            assert!(
                tls::connect(s, "wss://different.invalid/collab", config.clone())
                    .await
                    .is_err()
            );
            let mut ws = tls::connect(TcpStream::connect(addr).await.unwrap(), &uri, config)
                .await
                .unwrap();
            let data = vec![0xa5; 256 * 1024];
            ws.send(data.clone()).await.unwrap();
            assert_eq!(ws.receive().await.unwrap().unwrap(), data);
            let (mut ws, mut auth) = tls::connect_private(
                TcpStream::connect(addr).await.unwrap(),
                &uri,
                &peer,
                invite,
                ParticipantAuth::Pinned(pin),
            )
            .await
            .unwrap();
            ws.send(auth.session.seal(b"document").unwrap())
                .await
                .unwrap();
            server.await.unwrap();
        });
}
