//! The engine request loop submits blocking network operations without waiting for them.
use super::reach::{
    catalog::{Directory, Source},
    diagnose,
    http::Client,
    status,
};
use serde_json::{Value, json};
use std::{
    io,
    path::PathBuf,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    runtime::{Builder, Runtime},
    sync::Semaphore,
};

pub struct Command {
    pub name: &'static str,
    pub description: &'static str,
    pub public: bool,
}
pub const COMMANDS: &[Command] = &[
    Command { name: "collab.archive.status", description: "종료한 협업 공간에 따로 보관된 변경 수를 확인합니다.", public: true },
    Command { name: "collab.archive.list", description: "종료 후 도착한 변경과 적용 가능 여부를 확인합니다.", public: true },
    Command { name: "collab.archive.preview", description: "종료 후 도착한 변경을 현재 문서와 비교합니다.", public: true },
    Command { name: "collab.archive.apply", description: "종료 후 도착한 변경에 대한 호스트의 결정을 기록하고 적용합니다.", public: false },
    Command { name: "collab.archive.collect", description: "종료 뒤 도착한 문서 변경을 중계 서버에서 받아 별도로 보관합니다.", public: false },
    Command { name: "collab.workingCopy.localEdits", description: "할당이 종료된 개체의 로컬 수정 내용을 내보내기 위해 읽습니다.", public: false },
    Command { name: "collab.workingCopy.remove", description: "참여자가 확인한 이 기기의 작업 사본 폴더를 삭제합니다.", public: false },
    Command {name:"collab.history.list",description:"할당 범위에서 열 수 있는 호스트 버전을 조회합니다.",public:false},
    Command {name:"collab.history.get",description:"선택한 호스트 버전의 할당된 페이지를 받습니다.",public:false},
    Command { name: "collab.net.settings", description: "이 기기의 협업 포트와 지역별 중계 서버 설정을 조회하거나 저장합니다.", public: false },
    Command { name: "collab.net.portMap", description: "협업 포트의 공유기 연결을 만들거나 갱신 또는 해제합니다.", public: false },
    Command { name: "collab.net.firewallAllow", description: "사용자가 확인한 협업 포트를 시스템 방화벽에서 허용합니다.", public: false },
    Command {name: "collab.files.receivedAgain", description: "복원 후 다시 수신한 문서 변경을 조회합니다.", public: true},
    Command {name: "collab.assets.cleanupPreview", description: "정리할 자산 기록의 수와 용량을 확인합니다.", public: false},
    Command {name: "collab.assets.cleanup", description: "호스트가 확인한 미참조 자산 기록을 정리합니다.", public: false},
    Command {name: "collab.files.markDeleted", description: "호스트가 지정한 자산 버전을 자동 복구에서 제외합니다.", public: false},
    Command {name: "collab.files.undoDeletion", description: "자산 버전의 자동 복구를 다시 허용합니다.", public: false},
    Command {
        name: "collab.files.check",
        description: "프로젝트 자산의 누락 또는 외부 변경을 확인합니다.",
        public: true,
    },
    Command {
        name: "collab.files.recover",
        description: "누락된 프로젝트 자산을 검증된 사본에서 복구합니다.",
        public: true,
    },
    Command {
        name: "collab.workingCopy.get",
        description: "할당된 문서와 자산을 받습니다. previousCopy를 지정하면 이전 작업 사본의 변경을 비교해 전송합니다.",
        public: false,
    },
    Command {
        name: "collab.assets.send",
        description: "프로젝트 자산을 전송하고 검사 결과를 반환합니다. requiredBleedMm으로 광고의 최소 도련을 지정할 수 있습니다.",
        public: false,
    },
    Command {
        name: "collab.review.finish",
        description: "승인하고 잠근 할당을 마감합니다.",
        public: true,
    },
    Command {
        name: "collab.submit",
        description: "현재 할당의 편집 버전을 서명하여 제출합니다.",
        public: true,
    },
    Command {
        name: "collab.changes.fetch",
        description: "할당된 문서의 변경 내용을 받습니다.",
        public: false,
    },
    Command {
        name: "collab.changes.send",
        description: "작업 사본에서 편집한 개체를 보냅니다.",
        public: false,
    },
    Command {
        name: "collab.space.moveRegion",
        description: "협업 공간을 다른 지역의 중계 서버로 옮깁니다.",
        public: false,
    },
    Command {
        name: "collab.chat.send",
        description: "채널에 메시지를 보냅니다.",
        public: false,
    },
    Command {
        name: "collab.chat.list",
        description: "채널의 메시지를 표시합니다.",
        public: false,
    },
    Command {
        name: "collab.chat.markRead",
        description: "메시지를 읽음으로 표시합니다.",
        public: false,
    },
    Command {
        name: "collab.chat.rooms",
        description: "참여 중인 채널을 표시합니다.",
        public: false,
    },
    Command {
        name: "collab.chat.createRoom",
        description: "참여자를 선택해 채널을 만듭니다.",
        public: false,
    },
    Command {
        name: "collab.chat.edit",
        description: "보낸 메시지를 수정합니다.",
        public: false,
    },
    Command {
        name: "collab.chat.delete",
        description: "메시지를 삭제합니다.",
        public: false,
    },
    Command {
        name: "collab.chat.pin",
        description: "메시지의 고정 상태를 변경합니다.",
        public: false,
    },
    Command {
        name: "collab.chat.resolve",
        description: "메시지의 해결 상태를 변경합니다.",
        public: false,
    },
    Command {
        name: "collab.chat.capture",
        description: "문서 참조를 준비합니다.",
        public: false,
    },
    Command {
        name: "collab.chat.thumbnail",
        description: "메시지의 미리 보기를 표시합니다.",
        public: false,
    },
    Command {
        name: "collab.chat.shareImage",
        description: "이미지만 공유합니다.",
        public: false,
    },
    Command {
        name: "collab.chat.restrict",
        description: "채널 참여자의 채팅 제한을 변경합니다.",
        public: false,
    },
    Command {
        name: "collab.chat.typing",
        description: "채널에 입력 중 상태를 알립니다.",
        public: false,
    },
    Command {
        name: "collab.join",
        description: "초대를 사용해 협업 공간에 참여합니다.",
        public: false,
    },
    Command {
        name: "collab.leave",
        description: "이 기기의 협업 연결을 종료합니다.",
        public: false,
    },
    Command {
        name: "collab.servers.list",
        description: "공식 협업 서버와 지역 목록을 표시합니다.",
        public: true,
    },
    Command {
        name: "collab.servers.refresh",
        description: "서명된 공식 서버 목록을 갱신하고 응답 시간을 측정합니다.",
        public: true,
    },
    Command {
        name: "collab.net.test",
        description: "지정한 포트에서 협업 연결 상태를 진단합니다.",
        public: false,
    },
    Command {
        name: "collab.space.create",
        description: "프로젝트에 협업 공간을 만듭니다. 기준 기록을 잃은 프로젝트는 reopen으로 새 공간을 시작합니다.",
        public: false,
    },
    Command {
        name: "collab.host.exportKey",
        description: "호스트 키를 암호화하여 내보내고 이 기기의 운영을 종료합니다.",
        public: false,
    },
    Command {
        name: "collab.host.importKey",
        description: "암호화된 호스트 키로 이 기기에서 공간을 엽니다.",
        public: false,
    },
    Command {
        name: "collab.host.confirm",
        description: "참여자가 호스트 기기 변경을 확인합니다.",
        public: false,
    },
    Command {
        name: "collab.space.open",
        description: "프로젝트의 협업 공간을 엽니다.",
        public: false,
    },
    Command {
        name: "collab.space.close",
        description: "협업 공간을 종료합니다.",
        public: false,
    },
    Command {
        name: "collab.member.add",
        description: "참여자를 등록합니다.",
        public: false,
    },
    Command {
        name: "collab.member.update",
        description: "참여자 정보를 변경합니다.",
        public: false,
    },
    Command {
        name: "collab.member.remove",
        description: "참여자와 연결 기기의 접근을 해제합니다.",
        public: false,
    },
    Command {
        name: "collab.member.resetPassword",
        description: "참여자의 비밀번호를 재설정합니다.",
        public: false,
    },
    Command {
        name: "collab.invite.create",
        description: "참여자의 초대 정보를 가져옵니다.",
        public: false,
    },
    Command {
        name: "collab.device.remove",
        description: "기기의 협업 접근을 해제합니다.",
        public: false,
    },
    Command { name: "collab.assignmentPreview", description: "할당 경계에 걸친 개체와 소속 페이지를 확인합니다.", public: true },
    Command {
        name: "collab.assign",
        description: "선택한 페이지를 참여자에게 할당합니다.",
        public: true,
    },
    Command {
        name: "collab.reassign",
        description: "할당을 다른 참여자에게 이전합니다.",
        public: true,
    },
    Command {
        name: "collab.withdraw",
        description: "할당을 해제합니다.",
        public: true,
    },
    Command {
        name: "collab.review.requestChanges",
        description: "제출한 할당에 수정을 요청합니다.",
        public: true,
    },
    Command {
        name: "collab.lock",
        description: "할당, 페이지 또는 개체를 잠급니다.",
        public: true,
    },
    Command {
        name: "collab.unlock",
        description: "할당, 페이지 또는 개체의 잠금을 해제합니다.",
        public: true,
    },
    Command {
        name: "collab.status",
        description: "협업 공간의 연결 상태와 참여자를 표시합니다.",
        public: true,
    },
    Command {
        name: "collab.assignments",
        description: "할당 목록을 표시합니다.",
        public: true,
    },
    Command {
        name: "collab.activity",
        description: "협업 활동 기록을 표시합니다.",
        public: true,
    },
    Command {
        name: "collab.submissions",
        description: "제출 기록을 표시합니다.",
        public: true,
    },
    Command {
        name: "collab.conflict.preview",
        description: "충돌한 두 버전의 내용과 페이지를 비교합니다.",
        public: true,
    },
    Command {
        name: "collab.conflict.resolve",
        description: "선택한 버전으로 충돌을 해결합니다.",
        public: true,
    },
    Command {
        name: "collab.submission.restore",
        description: "할당 내용을 선택한 제출 버전으로 복원합니다.",
        public: true,
    },
    Command {
        name: "collab.conflict.list",
        description: "충돌 목록을 표시합니다.",
        public: true,
    },
    Command {
        name: "collab.presence.list",
        description: "현재 볼 수 있는 참여자 위치를 표시합니다.",
        public: true,
    },
    Command {
        name: "collab.presence.follow",
        description: "선택한 기기의 위치를 따라갑니다.",
        public: false,
    },
    Command {
        name: "collab.presence.unfollow",
        description: "위치 따라가기를 중지합니다.",
        public: false,
    },
    Command {
        name: "collab.presence.update",
        description: "현재 보고 있는 페이지와 선택 위치를 전송합니다.",
        public: false,
    },
    Command {name: "collab.assets.sendVersion", description: "참여자가 외부에서 수정한 연결 이미지를 새 참조의 새 버전으로 호스트에 보내고, 할당된 프레임을 새 버전으로 바꿉니다. document, reference, observedHash가 필요합니다.", public: false},
];

impl Command {
    pub fn mutating(&self) -> bool {
        !matches!(
            self.name,
            "collab.files.check" | "collab.files.receivedAgain" | "collab.assets.cleanupPreview"
                | "collab.status" | "collab.archive.status" | "collab.archive.list" | "collab.archive.preview"
                | "collab.chat.list"
                | "collab.chat.rooms"
                | "collab.chat.thumbnail"
                | "collab.activity"
                | "collab.assignments" | "collab.assignmentPreview"
                | "collab.submissions"
                | "collab.conflict.list"
                | "collab.conflict.preview"
                | "collab.presence.list"
                | "collab.servers.list"
                | "collab.servers.refresh"
                | "collab.invite.create"
                | "collab.net.test"
        )
    }
}
fn source() -> Option<Source> {
    let url = option_env!("FOLIO_COLLAB_DIRECTORY_URL")?;
    let key = option_env!("FOLIO_COLLAB_DIRECTORY_PUBLIC_KEY")?;
    let mut public_key = [0; 32];
    if key.len() != 64 || !key.is_ascii() {
        return None;
    }
    for (i, b) in public_key.iter_mut().enumerate() {
        *b = u8::from_str_radix(&key[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(Source {
        url: url.into(),
        public_key,
    })
}

pub struct Service {
    pub(super) secrets: Arc<dyn super::vault::Secrets>,
    relay: Option<super::participant::RegionalRelays>,
    runtime: Option<Runtime>,
    slots: Arc<Semaphore>,
    host_jobs: tokio::sync::mpsc::Sender<Job>,
}
#[derive(Default)]
struct Rooms {
    host: Option<super::host::Running>,
    peer: Option<super::participant::Running>,
}
type Job = Box<dyn FnOnce(&mut Rooms) + Send>;
impl Service {
    pub fn restore_host(&self) -> io::Result<std::sync::mpsc::Receiver<Option<super::host::document::RestoreHost>>> {
        let (reply,rx) = std::sync::mpsc::channel();
        self.host_jobs.try_send(Box::new(move |rooms| {
            let _ = reply.send(rooms.host.as_ref().map(|h|h.restore_host()));
        })).map_err(|_|io::Error::other("협업 요청을 처리 중입니다. 다시 시도하십시오."))?;
        Ok(rx)
    }

    pub fn new() -> io::Result<Self> {
        Self::with_environment(Arc::new(super::vault::SystemSecrets), None)
    }

    pub fn with_environment(
        secrets: Arc<dyn super::vault::Secrets>,
        relay: Option<super::participant::RegionalRelays>,
    ) -> io::Result<Self> {
        let runtime = Builder::new_multi_thread()
            .enable_all()
            .worker_threads(2)
            .max_blocking_threads(4)
            .thread_name("folio-collab")
            .build()?;
        let (host_jobs, mut pending) = tokio::sync::mpsc::channel::<Job>(8);
        runtime.spawn(async move {
            let mut running = Rooms::default();
            while let Some(job) = pending.recv().await {
                match tokio::task::spawn_blocking(move || {
                    job(&mut running);
                    running
                })
                .await
                {
                    Ok(next) => running = next,
                    Err(_) => break,
                }
            }
        });
        Ok(Self {
            secrets,
            relay,
            host_jobs,
            runtime: Some(runtime),
            slots: Arc::new(Semaphore::new(8)),
        })
    }
    pub fn submit(
        &self,
        command: &'static Command,
        mut request: Value,
        settings: PathBuf,
        client: Client,
        project: impl FnOnce() -> io::Result<super::host::Project> + Send + 'static,
        deliver: impl Fn(Value) + Send + Sync + 'static,
    ) -> io::Result<()> {
        if !matches!(
            command.name,
            "collab.servers.list" | "collab.servers.refresh" | "collab.net.test"
        ) {
            let rt = self.runtime.as_ref().unwrap().handle().clone();
            let deliver: super::participant::Notify = Arc::new(deliver);
            let secrets = self.secrets.clone();
            let relay = self.relay.clone();
            let job = Box::new(move |rooms: &mut Rooms| {
                let result = (|| -> io::Result<Value> {
                    let name = command.name;
                    if name == "collab.net.settings" {
                        if let Some(value) = request.get("settings") {
                            let next: super::settings::Settings = serde_json::from_value(value.clone())?;
                            next.save(&settings, Directory::open(&settings, source()).list(super::host::now()))?;
                            return Ok(json!(next));
                        }
                        return Ok(json!(super::settings::Settings::read(&settings)?));
                    }
                    let mut p = project()?;
                    if name == "collab.workingCopy.localEdits" {
                        if request["document"] != p.document { return Err(super::host::missing()); }
                        let editor = &p.lock_document.as_ref().ok_or_else(super::host::missing)?.1;
                        return super::participant::access::local_edits(&p.root, &settings, &p.document, editor, p.catalog.as_ref().ok_or_else(super::host::missing)?);
                    }
                    if matches!(name, "collab.archive.status" | "collab.archive.collect") {
                        if (rooms.host.is_some() && name == "collab.archive.collect") || rooms.peer.is_some() { return Ok(Value::Null); }
                        let collect = name == "collab.archive.collect";
                        let routes = if collect {
                            let prefs = super::settings::Settings::read(&settings)?;
                            relay.or_else(|| client.tls.clone().map(|tls| super::participant::RegionalRelays {
                                endpoints: endpoints(Directory::open(&settings, source()).list(super::host::now()), prefs.relays), tls,
                            }))
                        } else { None };
                        return super::host::late::command(&rt, &p.root, &settings, &*secrets, &request, collect, routes);
                    }
                    if name == "collab.join" {
                        if rooms.host.is_some() || rooms.peer.is_some() {
                            return Err(io::Error::other("열려 있는 협업 공간이 있습니다."));
                        }
                        let directory = Directory::open(&settings, source());
                        let list = directory.list(super::host::now());
                        let region = super::host::field(&request["invite"], "region")?;
                        if !list.regions.iter().any(|r| r.id == region) {
                            return Err(super::host::missing());
                        }
                        let preferences = super::settings::Settings::read(&settings)?;
                        let relay = relay.clone().or_else(|| {
                            client
                                .tls
                                .clone()
                                .map(|tls| super::participant::RegionalRelays {
                                    endpoints: endpoints(list, preferences.relays),
                                    tls,
                                })
                        });
                        let mut peer = super::participant::Running::join(
                            &rt,
                            &p.root,
                            &settings,
                            &*secrets,
                            &request,
                            relay,
                            deliver.clone(),
                        )?;
                        if let (Some(q),Some(v))=(p.replica.take(),p.version.take()) {peer.receive_edits(q,v,deliver.clone());}
                        if let Some(read)=p.read_local.take() { peer.observe(read,deliver.clone()); }
                        rooms.peer=Some(peer);
                    }
                    if let Some(peer) = &rooms.peer {
                        if !peer.owns(&p.root) {
                            return Err(super::host::missing());
                        }

                        if name == "collab.submit" && request.get("versions").is_none() {
                            let editor = &p.lock_document.as_ref().ok_or_else(super::host::missing)?.1;
                            let assignment = super::host::field(&request, "assignment")?;
                            if request["document"] != p.document {
                                return Err(io::Error::other("제출할 문서의 작업 사본을 여십시오."));
                            }
                            request["versions"] = peer.local_versions(&p.root, &p.document, assignment, editor)?;
                        }
                        if name == "collab.assets.sendVersion" && request["document"] != p.document {
                            return Err(io::Error::other("새 버전을 보낼 작업 사본을 여십시오."));
                        }
                        let result = peer.command_at(&p.root, p.inspect_asset, name, &request)?;
                        if name == "collab.leave" {
                            rooms.peer = None;
                        }
                        return Ok(result);
                    }
                    let running = &mut rooms.host;
                    if matches!(name, "collab.space.create" | "collab.space.open" | "collab.host.importKey") {
                        if running.is_some() {
                            return Err(io::Error::other("열려 있는 협업 공간이 있습니다."));
                        }
                        let region = request
                            .get("region")
                            .map(|v| v.as_str().ok_or_else(super::host::missing))
                            .transpose()?
                            .unwrap_or("us-east-nyc");
                        if !Directory::open(&settings, source())
                            .list(super::host::now())
                            .regions
                            .iter()
                            .any(|r| r.id == region)
                        {
                            return Err(io::Error::other("선택한 협업 지역을 찾을 수 없습니다."));
                        }
                        let preferences = super::settings::Settings::read(&settings)?;
                        let default_address = format!("127.0.0.1:{}", preferences.port);
                        let addr = request
                            .get("listen")
                            .map(|v| v.as_str().ok_or_else(super::host::missing))
                            .transpose()?
                            .unwrap_or(&default_address)
                            .parse()
                            .map_err(|_| super::host::missing())?;
                        let key = if name == "collab.host.importKey" {
                            Some((std::path::Path::new(super::host::field(&request,"path")?), super::host::field(&request,"password")?))
                        } else { None };
                        *running = Some(super::host::Running::open(
                            &rt,
                            &p.root,
                            &settings,
                            secrets.clone(),
                            (name == "collab.space.create").then_some(region),
                            addr, name == "collab.space.create" && request["reopen"] == true, key,
                        )?);
                        running
                            .as_mut()
                            .unwrap()
                            .monitor(&rt, &p, deliver.clone())?;
                        let relay = relay.or_else(|| {
                            client.tls.clone().map(|tls| {
                                let directory = Directory::open(&settings, source());
                                super::participant::RegionalRelays {
                                    endpoints: endpoints(directory.list(super::host::now()), preferences.relays),
                                    tls,
                                }
                            })
                        });
                        if let Some(relay) = relay {
                            running.as_mut().unwrap().connect_relays(
                                &rt,
                                relay.endpoints,
                                relay.tls,
                            );
                        }
                    }
                    let active = running
                        .as_ref()
                        .filter(|r| r.root == p.root)
                        .ok_or_else(super::host::missing)?;
                    if let Some(queue) = p.queue {
                        active.set_queue(queue)?;
                    }
                    active.observe(deliver.clone())?;
                    if matches!(name, "collab.files.check" | "collab.files.recover") {
                        active.register_files(&p.document, &p.references)?;
                    }
                    if name == "collab.space.close" && !active.prepare_close(&rt, request.get("expectedPending"))? {
                        return Ok(json!({"closed":false,"closing":true,"deliveryPending":true}));
                    }
                    let result = active.command_with_document(name, &request, p.catalog.as_ref(), p.lock_document.as_ref().map(|(f,e)|(f.as_path(),e)), p.close_release.as_ref())?;
                    if matches!(name,"collab.space.close" | "collab.host.exportKey") {
                        *running = None;
                    }
                    Ok(result)
                })();
                match result {
                    Ok(v) => {
                        if command.mutating() {
                            deliver(
                                json!({"event":"collab.status.changed","command":command.name}),
                            );
                        }
                        deliver(json!({"id":request["id"],"ok":true,"result":v}));
                    }
                    Err(e) => deliver(
                        json!({"id":request["id"],"ok":false,"code":"collabRequestFailed","error":e.to_string()}),
                    ),
                }
            });
            return self.host_jobs.try_send(job).map_err(|_| {
                io::Error::other("처리 중인 협업 요청이 많습니다. 잠시 후 다시 시도하십시오.")
            });
        }
        let permit = self.slots.clone().try_acquire_owned().map_err(|_| {
            io::Error::other("처리 중인 협업 요청이 많습니다. 잠시 후 다시 시도하십시오.")
        })?;
        self.runtime.as_ref().expect("active collaboration runtime").spawn_blocking(move || {
            let _permit=permit;
            let progress = |stage| deliver(json!({"event":"collab.net.progress","test":request["test"],"stage":stage}));
            match run(command.name,&request,&settings,&client,&progress) {
                Ok(result) => {
                    if command.name=="collab.servers.refresh" {
                        deliver(json!({"event":"collab.servers.updated","revision":result["revision"]}));
                    }
                    deliver(json!({"id":request["id"],"ok":true,"result":result}));
                }
                Err(e) => deliver(json!({"id":request["id"],"ok":false,"code":"collabRequestFailed","error":e.to_string()})),
            }
        });
        Ok(())
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_timeout(Duration::from_millis(250));
        }
    }
}
fn run(name: &str, req: &Value, settings: &std::path::Path, client: &Client, progress: &dyn Fn(&'static str)) -> io::Result<Value> {
    if name == "collab.net.test" {
        let options =
            serde_json::from_value(req.get("options").cloned().unwrap_or_else(|| json!({})))?;
        return Ok(json!(diagnose::with_progress(
            client,
            &diagnose::Witnesses::default(),
            &options,
            settings,
            progress
        )?));
    }
    let mut directory = Directory::open(settings, source());
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let mut catalog = json!(directory.list(now));
    if name == "collab.servers.refresh" {
        let fresh = directory.refresh(client, now)?;
        catalog = json!(fresh);
        for (index, region) in fresh.regions.iter().enumerate() {
            for (i, server) in region.servers.iter().enumerate() {
                catalog["regions"][index]["servers"][i]["status"] =
                    json!(status::check(client, server));
            }
        }
    }
    Ok(catalog)
}

fn endpoints(
    directory: &super::reach::catalog::Catalog,
    overrides: std::collections::BTreeMap<String, String>,
) -> std::collections::BTreeMap<String, String> {
    directory
        .regions
        .iter()
        .filter_map(|r| {
            r.servers
                .iter()
                .find_map(|s| s.endpoint.as_ref())
                .map(|e| (r.id.clone(), e.address.clone()))
        })
        .chain(overrides)
        .collect()
}
