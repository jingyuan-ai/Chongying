use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("数据库错误：{0}")]
    Db(#[from] rusqlite::Error),
    #[error("{0}")]
    Message(String),
    #[error("已有扫描或刷新在进行，请等它完成或先取消")]
    Busy,
}

impl Error {
    pub fn msg(message: impl Into<String>) -> Self {
        Self::Message(message.into())
    }
}
