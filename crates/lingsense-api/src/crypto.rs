//! 前后端通信加密：SM2 包裹 SM4 会话密钥，SM4-CBC 加密 JSON 正文，SM3 摘要防篡改。
//!
//! 协议（请求头 `X-Encrypted: sm2+sm4+sm3`）：
//! - 请求头 `X-Encrypted-Key`：十六进制 SM2 密文（C1‖C3‖C2，C1 为 `04` 开头的未压缩点），
//!   明文为 32 位十六进制的随机 SM4 会话密钥；
//! - 请求 / 响应体：`base64(IV ‖ SM4-CBC(PKCS7) 密文 ‖ SM3 摘要)`，IV 随机 16 字节，响应沿用
//!   请求的 SM4 会话密钥；摘要为 32 字节，取 `SM3(会话密钥 ‖ IV ‖ 密文)`，先校验摘要再解密；
//! - 只处理 `/api/v1/` 下的 JSON 正文；未带加密头时请求与响应均按明文处理，非 JSON 内容
//!   与附件下载原样透传。请求为空的 GET / DELETE 只带加密头与 `X-Encrypted-Key` 也能获得
//!   加密响应；
//! - 配置 `required_paths` 时，命中路径且未带合法加密头的明文请求会被拒绝
//!   （`400 invalid_arguments`，`details.reason = encryption_required`）；
//! - 脚本业务接口 `/api/v1/scripts/{id}/invoke`、`/api/v1/scripts/{id}/schema` 是否强制加密
//!   由对应脚本清单的 `require_encryption` 开关决定（默认开启）。

use std::sync::Arc;

use axum::Json;
use axum::body::{Body, to_bytes};
use axum::extract::{FromRef, Request, State};
use axum::http::header::{
    ACCEPT_LANGUAGE, CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit};
use lingsense_core::error::ErrorCode;
use lingsense_core::i18n::Locale;
use lingsense_rhai::ScriptHost;
use serde::Serialize;
use serde_json::json;
use sm2::pke::DecryptingKey;
use sm3::{Digest, Sm3};

use crate::AppState;
use crate::error::ApiError;
use crate::request_id::RequestId;

/// 标记请求 / 响应正文是否加密的 HTTP 头。
pub const ENCRYPTED_HEADER: &str = "x-encrypted";
/// 承载 SM2 包裹 SM4 会话密钥的请求头。
pub const ENCRYPTED_KEY_HEADER: &str = "x-encrypted-key";
/// 当前唯一支持的算法标识。
pub const ALGORITHM: &str = "sm2+sm4+sm3";

/// 业务 API 前缀；只有该前缀下的 JSON 正文参与加解密。
const API_PREFIX: &str = "/api/v1/";
/// 加解密允许的最大正文长度（字节）；Base64 后密文较明文约膨胀 1.37 倍。
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
const BLOCK_SIZE: usize = 16;
const IV_SIZE: usize = 16;
const SM4_KEY_SIZE: usize = 16;
/// SM3 摘要长度（字节）。
const TAG_SIZE: usize = 32;
const JSON_CONTENT_TYPE_PREFIX: &str = "application/json";
const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

type Sm4CbcEncryptor = cbc::Encryptor<sm4::Sm4>;
type Sm4CbcDecryptor = cbc::Decryptor<sm4::Sm4>;

/// 通信加密上下文：持有 SM2 私钥与可下发的公钥，负责 SM2 解包与 SM4 加解密。
#[derive(Clone)]
pub struct CryptoContext {
    decrypting_key: DecryptingKey,
    public_key_hex: String,
    required_paths: Vec<String>,
}

impl std::fmt::Debug for CryptoContext {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("CryptoContext(***)")
    }
}

impl CryptoContext {
    /// 解析 64 位十六进制 SM2 私钥，并推导 SEC1 未压缩公钥（`04‖X‖Y`）。
    pub fn from_private_hex(value: &str) -> Result<Self, String> {
        let trimmed = value.trim();
        if trimmed.len() != 64 {
            return Err(format!("expected 64 hex characters, got {}", trimmed.len()));
        }
        let bytes = decode_hex(trimmed)?;
        let decrypting_key =
            DecryptingKey::from_slice(&bytes).map_err(|_| "invalid sm2 private key".to_owned())?;
        let public_key_hex = encode_hex(&decrypting_key.encrypting_key().to_sec1_bytes());
        Ok(Self {
            decrypting_key,
            public_key_hex,
            required_paths: Vec::new(),
        })
    }

    /// 可公开下发的 SM2 公钥（SEC1 未压缩点十六进制）。
    pub fn public_key_hex(&self) -> &str {
        &self.public_key_hex
    }

    /// 设置强制加密的接口路径模式（`*` 匹配任意字符序列）。
    pub fn with_required_paths(mut self, required_paths: Vec<String>) -> Self {
        self.required_paths = required_paths;
        self
    }

    /// 路径是否命中强制加密模式。
    fn is_required_path(&self, path: &str) -> bool {
        self.required_paths
            .iter()
            .any(|pattern| crate::whitelist::glob_match(pattern, path))
    }

    /// 解密 `X-Encrypted-Key` 中的 SM2 密文，得到 16 字节 SM4 会话密钥。
    pub fn unwrap_sm4_key(&self, encrypted_key_hex: &str) -> Result<[u8; SM4_KEY_SIZE], String> {
        let ciphertext = decode_hex(encrypted_key_hex.trim())?;
        let plaintext = self
            .decrypting_key
            .decrypt(&ciphertext)
            .map_err(|_| "failed to decrypt sm2 key".to_owned())?;
        let key_hex =
            std::str::from_utf8(&plaintext).map_err(|_| "sm4 key is not valid utf-8".to_owned())?;
        let key_bytes = decode_hex(key_hex.trim())?;
        key_bytes
            .try_into()
            .map_err(|_| "sm4 key must be 16 bytes".to_owned())
    }

    /// 用会话密钥加密正文，返回 `base64(IV ‖ SM4-CBC 密文 ‖ SM3 摘要)`。
    pub fn encrypt(&self, key: &[u8; SM4_KEY_SIZE], plaintext: &[u8]) -> Result<String, String> {
        let mut iv = [0u8; IV_SIZE];
        getrandom::fill(&mut iv).map_err(|error| format!("failed to generate iv: {error}"))?;
        let key_bytes = *key;
        let ciphertext = Sm4CbcEncryptor::new(&key_bytes.into(), &iv.into())
            .encrypt_padded_vec::<Pkcs7>(plaintext);
        let tag = sm3_tag(&key_bytes, &iv, &ciphertext);
        let mut payload = Vec::with_capacity(IV_SIZE + ciphertext.len() + TAG_SIZE);
        payload.extend_from_slice(&iv);
        payload.extend_from_slice(&ciphertext);
        payload.extend_from_slice(&tag);
        Ok(STANDARD.encode(payload))
    }

    /// 校验 SM3 摘要后解密 `base64(IV ‖ SM4-CBC 密文 ‖ SM3 摘要)`。
    pub fn decrypt(&self, key: &[u8; SM4_KEY_SIZE], encoded: &str) -> Result<Vec<u8>, String> {
        let payload = STANDARD
            .decode(encoded.trim())
            .map_err(|_| "invalid base64".to_owned())?;
        if payload.len() < IV_SIZE + BLOCK_SIZE + TAG_SIZE {
            return Err("ciphertext is too short".to_owned());
        }
        let (body, tag) = payload.split_at(payload.len() - TAG_SIZE);
        let (iv, ciphertext) = body.split_at(IV_SIZE);
        if ciphertext.len() % BLOCK_SIZE != 0 {
            return Err("ciphertext length is not a multiple of block size".to_owned());
        }
        let Ok(iv_bytes) = <[u8; IV_SIZE]>::try_from(iv) else {
            return Err("invalid iv length".to_owned());
        };
        let key_bytes = *key;
        let expected = sm3_tag(&key_bytes, &iv_bytes, ciphertext);
        if !constant_time_eq(&expected, tag) {
            return Err("sm3 digest mismatch".to_owned());
        }
        Sm4CbcDecryptor::new(&key_bytes.into(), &iv_bytes.into())
            .decrypt_padded_vec::<Pkcs7>(ciphertext)
            .map_err(|_| "invalid padding".to_owned())
    }
}

/// 允许处理器只依赖加密上下文（由 [`AppState`] 投影）。
impl FromRef<AppState> for Option<CryptoContext> {
    fn from_ref(state: &AppState) -> Self {
        state.crypto.clone()
    }
}

/// 通信加密公钥响应；`enabled = false` 表示服务端未启用通信加密。
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CryptoPublicKeyDto {
    /// 是否启用通信加密。
    pub enabled: bool,
    /// 算法标识；未启用时为空。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub algorithm: Option<String>,
    /// SM2 公钥（SEC1 未压缩点十六进制）；未启用时为空。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_key: Option<String>,
}

/// 获取通信加密公钥（免登录、明文返回）；未启用时返回 `enabled = false`。
#[utoipa::path(
    get,
    path = "/api/v1/crypto/public-key",
    tag = "crypto",
    responses((status = 200, description = "通信加密公钥", body = CryptoPublicKeyDto))
)]
pub async fn public_key(State(crypto): State<Option<CryptoContext>>) -> Json<CryptoPublicKeyDto> {
    match crypto {
        Some(crypto) => Json(CryptoPublicKeyDto {
            enabled: true,
            algorithm: Some(ALGORITHM.to_owned()),
            public_key: Some(crypto.public_key_hex().to_owned()),
        }),
        None => Json(CryptoPublicKeyDto {
            enabled: false,
            algorithm: None,
            public_key: None,
        }),
    }
}

/// 通信加密层状态：加密上下文与脚本运行时句柄（用于读取脚本清单的加密开关）。
#[derive(Clone)]
pub struct LayerState {
    /// 加密上下文；`None` 表示未启用通信加密。
    pub context: Option<CryptoContext>,
    /// 脚本运行时句柄；`None` 时不做脚本业务加密开关判断（测试用）。
    pub scripts: Option<Arc<ScriptHost>>,
}

/// 中间件入口。
pub async fn layer(State(state): State<LayerState>, request: Request, next: Next) -> Response {
    let path = request.uri().path().to_owned();
    if !path.starts_with(API_PREFIX) {
        return next.run(request).await;
    }
    // 实时升级握手由网关自行验票，不因强制加密路径配置被拦截，也不套用应用层信封加密。
    if crate::realtime::is_upgrade_path(&path) {
        return next.run(request).await;
    }
    let encrypted = wants_encryption(request.headers());
    let request_id = request
        .extensions()
        .get::<RequestId>()
        .cloned()
        .unwrap_or_else(|| RequestId("unknown".to_owned()));
    let locale = Locale::from_accept_language(
        request
            .headers()
            .get(ACCEPT_LANGUAGE)
            .and_then(|value| value.to_str().ok()),
    );

    // 强制加密：静态路径配置，或脚本清单开关开启的 invoke / schema 业务接口；
    // 通信加密整体未启用（无 SM2 私钥）时不做此校验。
    let required = state.context.is_some()
        && (state
            .context
            .as_ref()
            .is_some_and(|context| context.is_required_path(&path))
            || script_requires_encryption(&state.scripts, &path));
    if required && !encrypted {
        return invalid_arguments(&request_id, locale, "encryption_required");
    }
    if !encrypted {
        return next.run(request).await;
    }
    let Some(crypto) = state.context.as_ref() else {
        tracing::warn!(path = %path, "encrypted request received but crypto.sm2_private_key is not configured");
        return ApiError::new(&request_id, ErrorCode::Internal, locale).into_response();
    };

    let encrypted_key = request
        .headers()
        .get(ENCRYPTED_KEY_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let Some(encrypted_key) = encrypted_key else {
        return invalid_arguments(&request_id, locale, "missing_encrypted_key");
    };
    let key = match crypto.unwrap_sm4_key(&encrypted_key) {
        Ok(key) => key,
        Err(reason) => {
            tracing::debug!(path = %path, reason = %reason, "failed to decrypt sm4 key");
            return invalid_arguments(&request_id, locale, "invalid_encrypted_key");
        }
    };

    let (mut parts, body) = request.into_parts();
    let raw = match to_bytes(body, MAX_BODY_BYTES).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return ApiError::new(&request_id, ErrorCode::PayloadTooLarge, locale).into_response();
        }
    };
    let plaintext = if raw.is_empty() {
        Vec::new()
    } else {
        let decoded = std::str::from_utf8(&raw).ok().and_then(|text| {
            crypto
                .decrypt(&key, text)
                .inspect_err(|reason| {
                    tracing::debug!(path = %path, reason = %reason, "failed to decrypt request body");
                })
                .ok()
        });
        let Some(plaintext) = decoded else {
            return invalid_arguments(&request_id, locale, "invalid_ciphertext");
        };
        plaintext
    };
    if let Ok(value) = HeaderValue::from_str(&plaintext.len().to_string()) {
        parts.headers.insert(CONTENT_LENGTH, value);
    }
    let request = Request::from_parts(parts, Body::from(plaintext));

    let response = next.run(request).await;
    encrypt_response(crypto, &key, &request_id, locale, response).await
}

/// 解析脚本业务路径（`/api/v1/scripts/{id}/invoke` 或 `/schema`）中的脚本 ID。
fn script_business_id(path: &str) -> Option<&str> {
    let rest = path.strip_prefix("/api/v1/scripts/")?;
    let (id, action) = rest.split_once('/')?;
    if id.is_empty() || !matches!(action, "invoke" | "schema") {
        return None;
    }
    Some(id)
}

/// 脚本清单的 `require_encryption` 开关是否要求该业务路径强制加密。
fn script_requires_encryption(scripts: &Option<Arc<ScriptHost>>, path: &str) -> bool {
    let Some(scripts) = scripts else {
        return false;
    };
    let Some(id) = script_business_id(path) else {
        return false;
    };
    scripts.current().requires_encryption(id).unwrap_or(false)
}

/// 构造参数错误信封。
fn invalid_arguments(request_id: &RequestId, locale: Locale, reason: &'static str) -> Response {
    ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
        .with_details(json!({ "reason": reason }))
        .into_response()
}

/// 请求头是否声明正文使用当前算法加密。
fn wants_encryption(headers: &HeaderMap) -> bool {
    headers
        .get(ENCRYPTED_HEADER)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case(ALGORITHM))
}

/// 加密 JSON 响应体；非 JSON、附件下载与空正文原样返回。
async fn encrypt_response(
    crypto: &CryptoContext,
    key: &[u8; SM4_KEY_SIZE],
    request_id: &RequestId,
    locale: Locale,
    response: Response,
) -> Response {
    let is_json = !response.headers().contains_key(CONTENT_DISPOSITION)
        && response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.get(..JSON_CONTENT_TYPE_PREFIX.len()))
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(JSON_CONTENT_TYPE_PREFIX));
    if !is_json {
        return response;
    }

    let (mut parts, body) = response.into_parts();
    let bytes = match to_bytes(body, MAX_BODY_BYTES).await {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::error!(error = %error, "failed to read response body for encryption");
            return ApiError::new(request_id, ErrorCode::Internal, locale).into_response();
        }
    };
    if bytes.is_empty() {
        return Response::from_parts(parts, Body::empty());
    }
    match crypto.encrypt(key, &bytes) {
        Ok(cipher) => {
            parts.headers.insert(
                CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            );
            if let Ok(value) = HeaderValue::from_str(&cipher.len().to_string()) {
                parts.headers.insert(CONTENT_LENGTH, value);
            }
            parts.headers.insert(
                HeaderName::from_static(ENCRYPTED_HEADER),
                HeaderValue::from_static(ALGORITHM),
            );
            // 加密响应绑定单次请求会话密钥，禁止任何层级缓存复用。
            parts
                .headers
                .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
            Response::from_parts(parts, Body::from(cipher))
        }
        Err(error) => {
            tracing::error!(error = %error, "failed to encrypt response body");
            ApiError::new(request_id, ErrorCode::Internal, locale).into_response()
        }
    }
}

/// 计算 `SM3(会话密钥 ‖ IV ‖ 密文)` 摘要；密钥为单次请求随机生成，摘要无法在未知密钥时伪造。
fn sm3_tag(key: &[u8; SM4_KEY_SIZE], iv: &[u8], ciphertext: &[u8]) -> [u8; TAG_SIZE] {
    let mut hasher = Sm3::new();
    hasher.update(key);
    hasher.update(iv);
    hasher.update(ciphertext);
    let digest = hasher.finalize();
    let mut tag = [0u8; TAG_SIZE];
    tag.copy_from_slice(&digest);
    tag
}

/// 常量时间比较摘要，避免按字节提前返回泄露时序信息。
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right) {
        diff |= a ^ b;
    }
    diff == 0
}

/// 解析十六进制字符串为字节。
fn decode_hex(value: &str) -> Result<Vec<u8>, String> {
    let bytes = value.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err("hex string must have even length".to_owned());
    }
    let mut output = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        output.push((hex_digit(pair[0])? << 4) | hex_digit(pair[1])?);
    }
    Ok(output)
}

/// 字节编码为小写十六进制。
fn encode_hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(HEX_DIGITS[(byte >> 4) as usize] as char);
        output.push(HEX_DIGITS[(byte & 0x0f) as usize] as char);
    }
    output
}

/// 解析单个十六进制字符。
fn hex_digit(byte: u8) -> Result<u8, String> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err("hex string contains non-hex characters".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 测试用 SM2 私钥与推导公钥（前端 sm-crypto 对同一私钥推导结果一致）。
    const TEST_PRIVATE_KEY: &str =
        "3ddd2a3679bf6f1dfc3b49d3e99114718e48ec170eb4e4d3a82052dab19e8b50";
    const TEST_PUBLIC_KEY: &str = "0412d4950f2e684e4747229d334ab4a029a94caa7506b22e2bb472cc4b65ead116c92353dda604544b2aa0a8a90202493eead66ed0dcc1e025380dfece3b6403d1";
    /// SM4 会话密钥（32 位十六进制文本）。
    const TEST_SM4_KEY_HEX: &str = "0123456789abcdeffedcba9876543210";
    /// sm-crypto `sm2.doEncrypt(TEST_SM4_KEY_HEX, TEST_PUBLIC_KEY, 1)` 结果补 `04` 前缀。
    const TEST_SM2_CIPHERTEXT: &str = "04a085bd036b1e2decd5bfa5343936b96b85104d1ec28f87fe5252137d059a4cf1e7967b5adf27808770696fc5956bee9200472b43979d27a413d266a883308acfa6da5f9db263a4727cdf08ba683ab031ec42d980a2b51cd507caef122cfb4ebb127df81e45aaed74820589ceb1aee458d7bc94b6cd18b3a102422738b896e1f7";
    /// sm-crypto 生成的 SM4-CBC 密文 + SM3 摘要正文。
    const TEST_SM4_PLAINTEXT: &str = r#"{"hello":"世界"}"#;
    const TEST_SM4_BODY: &str = "/ty6mHZUMhABI0VniavN70m2slN13c0+ZDYUSKcRXzNV1D4NbwWY7pWgfRomx9grXNwICjz0W2f9OMRuybj6hWuARl4rlVxifA+jO33wajk=";

    fn context() -> CryptoContext {
        CryptoContext::from_private_hex(TEST_PRIVATE_KEY).expect("valid key")
    }

    #[test]
    fn derives_public_key_and_validates_private_key() {
        let crypto = context();
        assert_eq!(crypto.public_key_hex(), TEST_PUBLIC_KEY);

        let cases = ["", "abcd", &"zz".repeat(32), &"00".repeat(32)];
        for input in cases {
            assert!(
                CryptoContext::from_private_hex(input).is_err(),
                "用例：{input}"
            );
        }
    }

    #[test]
    fn matches_required_path_patterns() {
        let crypto = context().with_required_paths(vec![
            "/api/v1/system/users".to_owned(),
            "/api/v1/system/users/*".to_owned(),
        ]);
        let cases = [
            ("/api/v1/system/users", true),
            ("/api/v1/system/users/123", true),
            ("/api/v1/system/users/123/status", true),
            ("/api/v1/system/users/role-options", true),
            ("/api/v1/system/usersX", false),
            ("/api/v1/me", false),
        ];
        for (path, expected) in cases {
            assert_eq!(crypto.is_required_path(path), expected, "用例：{path}");
        }
        assert!(!context().is_required_path("/api/v1/system/users"));
    }

    #[test]
    fn matches_script_management_required_paths() {
        let crypto = context().with_required_paths(vec![
            "/api/v1/scripts".to_owned(),
            "/api/v1/scripts/reload".to_owned(),
            "/api/v1/script-pages".to_owned(),
            "/api/v1/script-pages/*".to_owned(),
        ]);
        let cases = [
            ("/api/v1/scripts", true),
            ("/api/v1/scripts/reload", true),
            ("/api/v1/script-pages", true),
            ("/api/v1/script-pages/123/offline", true),
            // 脚本业务接口由清单 require_encryption 开关控制，不在静态路径名单内。
            ("/api/v1/scripts/asset_manage/invoke", false),
            ("/api/v1/scripts/asset_manage/schema", false),
            ("/api/v1/scriptsX", false),
            ("/api/v1/script-pagesX", false),
            ("/api/v1/me", false),
        ];
        for (path, expected) in cases {
            assert_eq!(crypto.is_required_path(path), expected, "用例：{path}");
        }
    }

    #[test]
    fn parses_script_business_paths() {
        let cases = [
            ("/api/v1/scripts/asset_manage/invoke", Some("asset_manage")),
            ("/api/v1/scripts/asset_manage/schema", Some("asset_manage")),
            ("/api/v1/scripts/asset_manage/other", None),
            ("/api/v1/scripts/asset_manage/invoke/extra", None),
            ("/api/v1/scripts", None),
            ("/api/v1/scripts/", None),
            ("/api/v1/me", None),
        ];
        for (path, expected) in cases {
            assert_eq!(script_business_id(path), expected, "用例：{path}");
        }
    }

    #[test]
    fn unwraps_sm4_key_produced_by_sm_crypto() {
        let key = context()
            .unwrap_sm4_key(TEST_SM2_CIPHERTEXT)
            .expect("unwrap");
        assert_eq!(encode_hex(&key), TEST_SM4_KEY_HEX);

        // 去掉 04 前缀、非法十六进制或缺省输入都应被拒绝。
        let no_prefix = TEST_SM2_CIPHERTEXT.strip_prefix("04").unwrap();
        assert!(context().unwrap_sm4_key(no_prefix).is_err());
        assert!(context().unwrap_sm4_key("not-hex").is_err());
    }

    #[test]
    fn decrypts_sm4_cbc_vector_from_sm_crypto() {
        let key: [u8; SM4_KEY_SIZE] = decode_hex(TEST_SM4_KEY_HEX).unwrap().try_into().unwrap();
        let plaintext = context().decrypt(&key, TEST_SM4_BODY).expect("decrypt");
        assert_eq!(plaintext, TEST_SM4_PLAINTEXT.as_bytes());
    }

    #[test]
    fn rejects_tampered_digest_or_ciphertext() {
        let key: [u8; SM4_KEY_SIZE] = decode_hex(TEST_SM4_KEY_HEX).unwrap().try_into().unwrap();
        let original = STANDARD.decode(TEST_SM4_BODY).expect("base64");

        // 篡改摘要最后一个字节。
        let mut tampered_tag = original.clone();
        let last = tampered_tag.len() - 1;
        tampered_tag[last] ^= 0x01;
        assert!(
            context()
                .decrypt(&key, &STANDARD.encode(&tampered_tag))
                .is_err()
        );

        // 篡改 IV 或密文中的任意一个字节。
        for index in [0, IV_SIZE, IV_SIZE + BLOCK_SIZE] {
            let mut tampered = original.clone();
            tampered[index] ^= 0x01;
            assert!(
                context()
                    .decrypt(&key, &STANDARD.encode(&tampered))
                    .is_err(),
                "篡改位置：{index}"
            );
        }

        // 截断摘要。
        let truncated = &original[..original.len() - TAG_SIZE];
        assert!(
            context()
                .decrypt(&key, &STANDARD.encode(truncated))
                .is_err()
        );
    }

    #[test]
    fn round_trips_sm4_encrypt_and_decrypt() {
        let key: [u8; SM4_KEY_SIZE] = decode_hex(TEST_SM4_KEY_HEX).unwrap().try_into().unwrap();
        let cases = [
            "",
            "plain",
            r#"{"username":"alice","password":"p@ss"}"#,
            r#"{"hello":"世界","multi":"会话密钥"}"#,
        ];
        for input in cases {
            let encoded = context().encrypt(&key, input.as_bytes()).expect("encrypt");
            let decoded = context().decrypt(&key, &encoded).expect("decrypt");
            assert_eq!(decoded, input.as_bytes(), "用例：{input}");
        }
    }

    #[test]
    fn rejects_malformed_ciphertext() {
        let key: [u8; SM4_KEY_SIZE] = decode_hex(TEST_SM4_KEY_HEX).unwrap().try_into().unwrap();
        let cases = [
            "not-base64!!!".to_owned(),
            STANDARD.encode([0u8; 20]),
            STANDARD.encode([0u8; 47]),
            // 长度合法但密钥不匹配，PKCS7 去填充应失败。
            STANDARD.encode([0u8; 32]),
        ];
        for input in cases {
            assert!(context().decrypt(&key, &input).is_err(), "用例：{input}");
        }
    }
}
