//! 密码策略、Argon2id 哈希与校验。

use argon2::Argon2;
use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};

use crate::error::AuthError;

/// 密码最小长度。
pub const MIN_PASSWORD_LEN: usize = 8;
/// 密码最大长度。
pub const MAX_PASSWORD_LEN: usize = 64;

/// 校验密码策略：8–64 字符，至少一个字母与一个数字，禁止空白。
pub fn validate_password(password: &str) -> Result<(), AuthError> {
    let length = password.chars().count();
    if !(MIN_PASSWORD_LEN..=MAX_PASSWORD_LEN).contains(&length) {
        return Err(AuthError::WeakPassword);
    }
    if password.chars().any(char::is_whitespace) {
        return Err(AuthError::WeakPassword);
    }
    let has_letter = password.chars().any(char::is_alphabetic);
    let has_digit = password.chars().any(char::is_numeric);
    if !has_letter || !has_digit {
        return Err(AuthError::WeakPassword);
    }
    Ok(())
}

/// 生成 Argon2id 口令散列。
pub fn hash_password(password: &str) -> Result<String, AuthError> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|error| {
            tracing::error!(error = %error, "password hashing failed");
            AuthError::Unavailable
        })
}

/// 校验明文与 PHC 散列；格式非法时视为不匹配。
pub fn verify_password(password: &str, encoded: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(encoded) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_policy_accepts_valid_passwords() {
        for password in ["LingSense@2026", "abc12345", "中文密码1234"] {
            assert!(validate_password(password).is_ok(), "用例：{password}");
        }
    }

    #[test]
    fn password_policy_rejects_weak_passwords() {
        for password in [
            "short1",
            "只有中文没有数字",
            "12345678",
            "abcdefgh",
            "abc 12345",
        ] {
            assert!(validate_password(password).is_err(), "用例：{password}");
        }
    }

    #[test]
    fn hash_verifies_round_trip() {
        let hash = hash_password("LingSense@2026").expect("hash");
        assert!(verify_password("LingSense@2026", &hash));
        assert!(!verify_password("Wrong@2026", &hash));
    }
}
