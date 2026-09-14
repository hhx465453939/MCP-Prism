use std::{
    collections::HashSet,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use hmac::{Hmac, Mac};
use rand::RngCore;
use secrecy::{ExposeSecret, SecretString};
use sha2::{Digest, Sha256};
use tokio::sync::RwLock;

use crate::error::{AppError, AppResult};

type HmacSha256 = Hmac<Sha256>;

/// 一个已签发的 wrapped key 的内存账本记录（供管理面板展示存活 key 概览）。
///
/// 只存不敏感元数据（client_id / 签发时间 / 到期时间 / 签名哈希）；
/// 签名哈希用于对照 `RevocationRegistry` 剔除已撤销项，**不暴露明文签名**。
#[derive(Debug, Clone)]
pub struct IssuedKeyRecord {
    pub client_id: String,
    pub issued_at_epoch: u64,
    pub expires_at_epoch: u64,
    signature_hash: String,
}

impl IssuedKeyRecord {
    fn new(claims: &WrappedApiKeyClaims, issued_at_epoch: u64) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(claims.signature.as_bytes());
        let signature_hash = hex::encode(hasher.finalize());
        Self {
            client_id: claims.client_id.clone(),
            issued_at_epoch,
            expires_at_epoch: claims.expiry,
            signature_hash,
        }
    }

    pub fn signature_hash(&self) -> &str {
        &self.signature_hash
    }

    pub fn is_valid_now(&self, now: u64) -> bool {
        self.expires_at_epoch > now
    }
}

#[derive(Debug, Clone)]
pub struct WrappedApiKeyService {
    secret: SecretString,
    /// 存活 key 内存账本（非持久化）：`issue` 时追加、`revoke`/`rotate` 按签名哈希对照撤回。
    /// 用 std 锁（仅服务端短临界区），保持 `issue` 同步签名与既有调用方不变。
    ledger: std::sync::RwLock<Vec<IssuedKeyRecord>>,
}

impl WrappedApiKeyService {
    pub fn new(secret: SecretString) -> Self {
        Self {
            secret,
            ledger: std::sync::RwLock::new(Vec::new()),
        }
    }

    pub fn issue(&self, client_id: &str, ttl: Duration) -> AppResult<String> {
        if client_id.trim().is_empty() {
            return Err(AppError::Validation(
                "client_id must not be empty".to_string(),
            ));
        }

        let issued_at = now_epoch();
        let expiry = issued_at + ttl.as_secs();
        let payload = format!("{client_id}:{expiry}");
        let signature = self.sign(&payload)?;
        let token = format!("mcp_prism_v1:{client_id}:{signature}:{expiry}");

        // 记入存活账本（供管理面板 keys 概览；不阻塞签发快速路径）
        let mut ledger = self
            .ledger
            .write()
            .map_err(|_| AppError::Internal("wrapped key ledger poisoned".to_string()))?;
        ledger.push(IssuedKeyRecord::new(
            &WrappedApiKeyClaims {
                client_id: client_id.to_string(),
                signature,
                expiry,
            },
            issued_at,
        ));
        Ok(token)
    }

    pub fn validate(&self, token: &str) -> AppResult<WrappedApiKeyClaims> {
        self.validate_inner(token)
    }

    fn validate_inner(&self, token: &str) -> AppResult<WrappedApiKeyClaims> {
        let parts: Vec<&str> = token.split(':').collect();
        if parts.len() != 4 {
            return Err(AppError::Auth("invalid wrapped key format".to_string()));
        }

        if parts[0] != "mcp_prism_v1" {
            return Err(AppError::Auth(
                "unsupported wrapped key version".to_string(),
            ));
        }

        let expiry = parts[3]
            .parse::<u64>()
            .map_err(|_| AppError::Auth("invalid wrapped key expiry".to_string()))?;
        if expiry <= now_epoch() {
            return Err(AppError::Auth("wrapped key expired".to_string()));
        }

        let payload = format!("{}:{}", parts[1], parts[3]);
        let expected = self.sign(&payload)?;
        if expected != parts[2] {
            return Err(AppError::Auth("wrapped key signature mismatch".to_string()));
        }

        Ok(WrappedApiKeyClaims {
            client_id: parts[1].to_string(),
            signature: parts[2].to_string(),
            expiry,
        })
    }

    fn sign(&self, payload: &str) -> AppResult<String> {
        let mut mac = <HmacSha256 as Mac>::new_from_slice(self.secret.expose_secret().as_bytes())
            .map_err(|err| AppError::Auth(err.to_string()))?;
        mac.update(payload.as_bytes());
        Ok(hex::encode(mac.finalize().into_bytes()))
    }

    /// 存活 key 概览（供 `GET /api/v1/admin/keys`）：
    /// 返回未过期且未被 `RevocationRegistry` 撤回的账本项；每项无明文签名。
    pub async fn alive_keys(
        &self,
        revocations: &RevocationRegistry,
    ) -> Vec<IssuedKeyRecord> {
        let now = now_epoch();
        let revoked_sigs = revocations.signatures.read().await;
        let revoked_clients = revocations.client_ids.read().await;
        let ledger = self
            .ledger
            .read()
            .map_err(|_| AppError::Internal("wrapped key ledger poisoned".to_string()))
            .unwrap_or_default();
        ledger
            .iter()
            .filter(|record| record.is_valid_now(now))
            .filter(|record| {
                !revoked_sigs.contains(record.signature_hash())
                    && !revoked_clients.contains(&record.client_id)
            })
            .cloned()
            .collect()
    }
}

#[derive(Debug, Clone)]
pub struct WrappedApiKeyClaims {
    pub client_id: String,
    pub signature: String,
    pub expiry: u64,
}

#[derive(Default)]
pub struct RevocationRegistry {
    client_ids: RwLock<HashSet<String>>,
    signatures: RwLock<HashSet<String>>,
}

impl RevocationRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn revoke_client(&self, client_id: &str) {
        self.client_ids.write().await.insert(client_id.to_string());
    }

    pub async fn revoke_token_signature(&self, signature: &str) {
        self.signatures.write().await.insert(signature.to_string());
    }

    pub async fn is_revoked(&self, claims: &WrappedApiKeyClaims) -> bool {
        self.client_ids.read().await.contains(&claims.client_id)
            || self.signatures.read().await.contains(&claims.signature)
    }
}

#[derive(Debug, Clone)]
pub struct SecretCipher {
    key: [u8; 32],
}

impl SecretCipher {
    pub fn new(secret: &SecretString) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(secret.expose_secret().as_bytes());
        let digest = hasher.finalize();
        let mut key = [0_u8; 32];
        key.copy_from_slice(&digest[..32]);
        Self { key }
    }

    pub fn encrypt(&self, plaintext: &str) -> AppResult<String> {
        let cipher = Aes256Gcm::new_from_slice(&self.key)
            .map_err(|err| AppError::Internal(err.to_string()))?;
        let mut nonce_bytes = [0_u8; 12];
        rand::rng().fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);
        let ciphertext = cipher
            .encrypt(nonce, plaintext.as_bytes())
            .map_err(|err| AppError::Internal(err.to_string()))?;

        Ok(format!(
            "{}.{}",
            STANDARD.encode(nonce_bytes),
            STANDARD.encode(ciphertext)
        ))
    }

    pub fn decrypt(&self, blob: &str) -> AppResult<String> {
        let parts: Vec<&str> = blob.split('.').collect();
        if parts.len() != 2 {
            return Err(AppError::Validation(
                "invalid encrypted secret blob".to_string(),
            ));
        }

        let nonce = STANDARD
            .decode(parts[0])
            .map_err(|err| AppError::Validation(err.to_string()))?;
        let ciphertext = STANDARD
            .decode(parts[1])
            .map_err(|err| AppError::Validation(err.to_string()))?;

        let cipher = Aes256Gcm::new_from_slice(&self.key)
            .map_err(|err| AppError::Internal(err.to_string()))?;
        let plaintext = cipher
            .decrypt(Nonce::from_slice(&nonce), ciphertext.as_ref())
            .map_err(|err| AppError::Auth(err.to_string()))?;

        String::from_utf8(plaintext).map_err(|err| AppError::Internal(err.to_string()))
    }
}

fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapped_key_round_trip() {
        let service =
            WrappedApiKeyService::new(SecretString::new("secret".to_string().into_boxed_str()));
        let token = service.issue("client-a", Duration::from_secs(60)).unwrap();
        let claims = service.validate(&token).unwrap();
        assert_eq!(claims.client_id, "client-a");
        assert!(!claims.signature.is_empty());
        assert!(claims.expiry > 0);
    }

    #[test]
    fn secret_cipher_round_trip() {
        let cipher = SecretCipher::new(&SecretString::new("enc".to_string().into_boxed_str()));
        let encrypted = cipher.encrypt("hello").unwrap();
        let decrypted = cipher.decrypt(&encrypted).unwrap();
        assert_eq!(decrypted, "hello");
    }
}
