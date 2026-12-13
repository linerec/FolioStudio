use folio_collab_relay::probe::{Probes, whoami};
use std::net::IpAddr;
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};

#[test]
fn only_the_requesting_peer_is_contacted_and_only_three_times() {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let intake = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
            let _client = TcpStream::connect(intake.local_addr().unwrap())
                .await
                .unwrap();
            let (accepted, _) = intake.accept().await.unwrap();
            assert_eq!(whoami(&accepted).unwrap(), IpAddr::from([127, 0, 0, 1]));
            let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let host = tokio::spawn(async move {
                for n in [1, 3, 3] {
                    let (mut callback, _) = listener.accept().await.unwrap();
                    callback.write_all(&[n; 32]).await.unwrap();
                }
            });
            let service = Probes::default();
            assert!(service.check(&accepted, port, &[1; 32]).await.unwrap());
            assert!(!service.check(&accepted, port, &[2; 32]).await.unwrap());
            assert!(service.check(&accepted, port, &[3; 32]).await.unwrap());
            assert_eq!(
                service
                    .check(&accepted, port, &[4; 32])
                    .await
                    .unwrap_err()
                    .kind(),
                std::io::ErrorKind::WouldBlock
            );
            host.await.unwrap();
        });
}
