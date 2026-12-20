//! LitBoard 共享 ID 和基础错误类型，提供非空校验与 serde 透明序列化。

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::fmt;

/// ID 为空时返回的错误。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmptyId;

impl fmt::Display for EmptyId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("id must not be empty")
    }
}

impl std::error::Error for EmptyId {}

macro_rules! define_id {
    ($name:ident) => {
        #[doc = concat!("稳定的 ", stringify!($name), "，保持旧库中的字符串身份。")]
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);

        impl $name {
            /// 创建一个非空 ID。
            pub fn new(value: impl Into<String>) -> Result<Self, EmptyId> {
                let value = value.into();
                if value.is_empty() {
                    return Err(EmptyId);
                }
                Ok(Self(value))
            }

            /// 返回 ID 的字符串视图。
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = EmptyId;

            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::new(value)
            }
        }

        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.0)
            }
        }
    };
}

define_id!(PaperId);
define_id!(AttachmentId);
define_id!(SessionId);
define_id!(RequestId);
define_id!(TaskId);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_keep_opaque_legacy_values() {
        let id = PaperId::new("p_旧ID").expect("non-empty id");
        assert_eq!(id.as_str(), "p_旧ID");
        assert_eq!(id.to_string(), "p_旧ID");
    }

    #[test]
    fn empty_ids_are_rejected() {
        assert_eq!(PaperId::new(""), Err(EmptyId));
    }
}
