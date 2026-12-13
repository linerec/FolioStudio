mod mail_asset;
mod mail_pieces;
pub mod assets;
pub mod commands;
pub mod reach;
pub mod vault;
pub mod connection;
pub mod host;
pub mod participant;
mod working_copy;
mod settings;

fn rollback() -> std::io::Error {
    std::io::Error::other("협업 프로젝트가 이전 버전으로 돌아갔습니다. 최근 프로젝트 사본을 확인하십시오.")
}
