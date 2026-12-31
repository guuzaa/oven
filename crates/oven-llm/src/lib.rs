//! `oven-llm` 核心能力层：统一的多 provider LLM 调用抽象。

mod domain;
mod provider;

pub use domain::*;
pub use provider::*;

/// 密钥包装类型（`secrecy` crate 的 `SecretString`），供需要显式包装 API key
/// 的调用方使用；普通调用方直接传 `String` / `&str` 即可，无需依赖 `secrecy`。
pub use secrecy::SecretString;

#[cfg(test)]
#[track_caller]
fn assert_json_roundtrip<T>(value: &T)
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let json = serde_json::to_string(value).unwrap();
    assert_eq!(&serde_json::from_str::<T>(&json).unwrap(), value);
}
