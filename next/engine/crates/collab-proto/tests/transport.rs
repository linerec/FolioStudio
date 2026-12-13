use folio_collab_proto::{
    frame::MAX_FRAME,
    transport::{MemoryTransport, Transport},
};

#[test]
fn duplex_order_size_and_peer_closure() {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let (mut a, mut b) = MemoryTransport::pair();
            assert!(a.send(vec![0; MAX_FRAME + 1]).await.is_err());
            for n in 0..4 {
                a.send(vec![n]).await.unwrap();
            }
            for n in 0..4 {
                assert_eq!(b.receive().await.unwrap(), Some(vec![n]));
            }
            b.send(vec![42]).await.unwrap();
            assert_eq!(a.receive().await.unwrap(), Some(vec![42]));
            drop(b);
            assert!(a.receive().await.unwrap().is_none());
            assert!(a.send(vec![1]).await.is_err());
        });
}
