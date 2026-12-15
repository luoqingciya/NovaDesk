use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use novadesk_protocol::register_transcript;
use rand_core::OsRng;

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
        let pk_arr: [u8; 32] = public_key
            .try_into()
            .map_err(|_| "invalid Ed25519 public key length".to_string())?;
        let sig_arr: [u8; 64] = signature
            .try_into()
            .map_err(|_| "invalid Ed25519 signature length".to_string())?;
        let vk = VerifyingKey::from_bytes(&pk_arr).map_err(|e| e.to_string())?;
        let sig = Signature::from_bytes(&sig_arr);
        vk.verify(&register_transcript(device_id, nonce), &sig)
            .map_err(|e| e.to_string())
    }
}
