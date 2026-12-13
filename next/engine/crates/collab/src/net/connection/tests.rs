use super::*;
use std::sync::Mutex;
struct Admissions(Mutex<Option<DevicePin>>);
impl Admission for Admissions {
    fn lookup(&self, h: &Hint) -> io::Result<Access> {
        if h.person != [7; 16] {
            return Err(denied());
        }
        match *self.0.lock().unwrap() {
            Some(pin) => Ok(Access::Resume(pin)),
            None => Ok(Access::Enroll([9; 32])),
        }
    }
    fn confirm(&self, _: &Hint, pin: DevicePin, _: &Access) -> io::Result<()> {
        let mut old = self.0.lock().unwrap();
        if old.is_some_and(|old| old != pin) {
            return Err(denied());
        }
        *old = Some(pin);
        Ok(())
    }
}
fn keys() -> DeviceKeys {
    let [a, b] = DeviceKeys::generate_seeds().unwrap();
    DeviceKeys::restore(&a, &b).unwrap()
}
#[test]
fn private_listener_enrolls_resumes_and_refuses_unregistered_key() {
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let listener =
            PrivateListener::bind("127.0.0.1:0".parse().unwrap(), vec!["localhost".into()])
                .await
                .unwrap();
        let addr = listener.socket.local_addr().unwrap();
        let uri = format!("wss://localhost:{}/collaboration", addr.port());
        let host = Host {
            keys: Arc::new(keys()),
            space: [3; 16],
            logins: InvitationLogins::default(),
            admission: Arc::new(Admissions(Mutex::new(None))),
        };
        let pin = host.keys.pin();
        let server = tokio::spawn(async move {
            for i in 0..3 {
                let (stream, _) = listener.socket.accept().await.unwrap();
                let result = listener.accept(stream, &host).await;
                if i == 2 {
                    assert!(result.is_err());
                    break;
                }
                let (_, mut channel) = result.unwrap();
                let request = channel.receive().await.unwrap().unwrap();
                assert_eq!(request, b"change");
                channel.send(b"receipt").await.unwrap();
            }
        });
        let participant = keys();
        let invite = Invitation {
            space: [3; 16],
            person: [7; 16],
        };
        for mode in [
            ParticipantAuth::Enroll(&[9; 32], Some(pin.fingerprint())),
            ParticipantAuth::Pinned(pin),
        ] {
            let mut channel = direct(addr, &uri, &participant, invite, mode)
                .await
                .unwrap();
            channel.send(b"change").await.unwrap();
            assert_eq!(channel.receive().await.unwrap().unwrap(), b"receipt");
        }
        assert!(
            direct(addr, &uri, &keys(), invite, ParticipantAuth::Pinned(pin))
                .await
                .is_err()
        );
        server.await.unwrap();
    })
}
