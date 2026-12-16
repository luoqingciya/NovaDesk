use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use novadesk_protocol::register_transcript;
use rand_core::OsRng;

const E2E_TRANSCRIPT_PREFIX: &str = "novadesk-e2e-v1:";

#[derive(Clone)]
pub struct DeviceKeypair {
    signing: SigningKey,
}

impl DeviceKeypair {
    pub fn generate() -> Self {
        Self {
            signing: SigningKey::generate(&mut OsRng),
        }
    }

    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self {
            signing: SigningKey::from_bytes(&seed),
        }
    }

    pub fn seed_bytes(&self) -> [u8; 32] {
        self.signing.to_bytes()
    }

    pub fn public_key_bytes(&self) -> Vec<u8> {
        self.signing.verifying_key().to_bytes().to_vec()
    }

    /// Short human-readable key fingerprint (first 8 bytes in grouped uppercase hex) for M1/M2 UI display.
    pub fn fingerprint(&self) -> String {
        let pk = self.signing.verifying_key().to_bytes();
        format!(
            "{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}",
            pk[0], pk[1], pk[2], pk[3], pk[4], pk[5], pk[6], pk[7]
        )
    }

    pub fn sign_register(&self, device_id: &str, nonce: &str) -> Vec<u8> {
        let transcript = register_transcript(device_id, nonce);
        self.signing.sign(&transcript).to_bytes().to_vec()
    }

    pub fn verify_register(
        public_key: &[u8],
        signature: &[u8],
        device_id: &str,
        nonce: &str,
    ) -> Result<(), String> {
        verify_ed25519(
            public_key,
            signature,
            &register_transcript(device_id, nonce),
        )
    }

    pub fn sign_e2e_ephemeral(
        &self,
        session_id: &str,
        role: &str,
        ephemeral_pub: &[u8; 32],
    ) -> Vec<u8> {
        let msg = e2e_transcript(session_id, role, ephemeral_pub);
        self.signing.sign(&msg).to_bytes().to_vec()
    }

    pub fn verify_e2e_ephemeral(
        public_key: &[u8],
        signature: &[u8],
        session_id: &str,
        role: &str,
        ephemeral_pub: &[u8; 32],
    ) -> Result<(), String> {
        let msg = e2e_transcript(session_id, role, ephemeral_pub);
        verify_ed25519(public_key, signature, &msg)
    }
}

fn e2e_transcript(session_id: &str, role: &str, ephemeral_pub: &[u8; 32]) -> Vec<u8> {
    let mut out = format!("{E2E_TRANSCRIPT_PREFIX}{session_id}:{role}:").into_bytes();
    out.extend_from_slice(ephemeral_pub);
    out
}

fn verify_ed25519(public_key: &[u8], signature: &[u8], message: &[u8]) -> Result<(), String> {
    let pk_arr: [u8; 32] = public_key
        .try_into()
        .map_err(|_| "invalid Ed25519 public key length".to_string())?;
    let sig_arr: [u8; 64] = signature
        .try_into()
        .map_err(|_| "invalid Ed25519 signature length".to_string())?;
    let vk = VerifyingKey::from_bytes(&pk_arr).map_err(|e| e.to_string())?;
    let sig = Signature::from_bytes(&sig_arr);
    vk.verify(message, &sig).map_err(|e| e.to_string())
}
