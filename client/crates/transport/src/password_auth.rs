use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};

const PASSWORD_KDF_ROUNDS: u32 = 10_000;
const OTP_ALPHABET: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
const OTP_LENGTH: usize = 6;

/// Derives a fixed 32-byte key from a user access password using iterated SHA-256.
pub fn derive_password_key(password: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"novadesk-pw-key-v1:");
    h.update(password.as_bytes());
    let mut digest: [u8; 32] = h.finalize().into();

    for round in 0..PASSWORD_KDF_ROUNDS {
        let mut iter = Sha256::new();
        iter.update(b"novadesk-pw-iter-v1:");
        iter.update(round.to_le_bytes());
        iter.update(digest);
        digest = iter.finalize().into();
    }
    digest
}

/// Computes a session-bound proof from `password_key`, `session_id`, and `callee_device_id`.
///
/// The signaling server only ever observes this 32-byte digest, never the plaintext password
/// or static derived password key.
pub fn compute_session_password_proof(
    password_key: &[u8; 32],
    session_id: &str,
    callee_device_id: &str,
) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"novadesk-pw-proof-v1:");
    h.update(session_id.as_bytes());
    h.update(b":");
    h.update(callee_device_id.as_bytes());
    h.update(b":");
    h.update(password_key);
    h.finalize().into()
}

/// Verifies a received `CallRequest.access_password_proof` in constant time.
pub fn verify_session_password_proof(
    proof: &[u8],
    expected_key: &[u8; 32],
    session_id: &str,
    callee_device_id: &str,
) -> bool {
    if proof.len() != 32 {
        return false;
    }
    let expected = compute_session_password_proof(expected_key, session_id, callee_device_id);
    let mut diff = 0u8;
    for (a, b) in proof.iter().zip(expected.iter()) {
        diff |= a ^ b;
    }
    std::hint::black_box(diff) == 0
}

/// Generates a 6-character random one-time password from an unambiguous alphabet (no 0/O/1/I).
pub fn generate_one_time_password() -> String {
    let mut raw = [0u8; OTP_LENGTH];
    OsRng.fill_bytes(&mut raw);
    raw.iter()
        .map(|b| OTP_ALPHABET[usize::from(*b) % OTP_ALPHABET.len()] as char)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_bound_proof_matches_and_rejects_wrong_inputs() {
        let key = derive_password_key("NovaSecret#2026");
        let wrong_key = derive_password_key("WrongSecret#2026");
        let proof = compute_session_password_proof(&key, "sess-123", "598370436");

        assert!(verify_session_password_proof(
            &proof,
            &key,
            "sess-123",
            "598370436"
        ));
        assert!(!verify_session_password_proof(
            &proof,
            &wrong_key,
            "sess-123",
            "598370436"
        ));
        assert!(!verify_session_password_proof(
            &proof,
            &key,
            "sess-other",
            "598370436"
        ));
        assert!(!verify_session_password_proof(
            &proof,
            &key,
            "sess-123",
            "221882261"
        ));
        assert!(!verify_session_password_proof(
            &proof[..16],
            &key,
            "sess-123",
            "598370436"
        ));
    }

    #[test]
    fn otp_generator_produces_unambiguous_6_char_codes() {
        let a = generate_one_time_password();
        let b = generate_one_time_password();
        assert_eq!(a.len(), 6);
        assert_eq!(b.len(), 6);
        for code in [&a, &b] {
            assert!(code.bytes().all(|ch| OTP_ALPHABET.contains(&ch)));
            assert!(!code.contains('0'));
            assert!(!code.contains('O'));
            assert!(!code.contains('1'));
            assert!(!code.contains('I'));
        }
    }
}
