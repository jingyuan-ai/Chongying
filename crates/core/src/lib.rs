//! 重影的核心：遍历目录、并行计算 MD5、把结果记在本地 SQLite 里，并找出完全相同的文件。

mod db;
mod engine;
mod error;
mod hashing;
mod model;
mod paths;
mod progress;
mod scan;

pub use engine::Engine;
pub use error::Error;
pub use model::*;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
