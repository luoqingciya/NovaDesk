package domain

import (
	"crypto/ed25519"
	"crypto/rand"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"strings"
	"time"
)

const voucherSignaturePrefix = "novadesk-relay-voucher-v1:"

var (
	ErrInvalidVoucher = errors.New("invalid relay voucher")
)

type VoucherClaims struct {
	TokenID     string    `json:"tid"`
	SessionID   string    `json:"sid"`
	DeviceID    string    `json:"did"`
	Role        RelayRole `json:"role"`
	ExpiresAtMs int64     `json:"exp"`
}

func NewTokenID() (string, error) {
	var raw [16]byte
	if _, err := rand.Read(raw[:]); err != nil {
		return "", err
	}
	var out [32]byte
	hex.Encode(out[:], raw[:])
	return string(out[:]), nil
}

func SignRelayVoucher(priv ed25519.PrivateKey, claims VoucherClaims) (string, error) {
	if len(priv) != ed25519.PrivateKeySize {
		return "", ErrInvalidVoucher
	}
	if strings.TrimSpace(claims.TokenID) == "" ||
		strings.TrimSpace(claims.SessionID) == "" ||
		strings.TrimSpace(claims.DeviceID) == "" ||
		(claims.Role != RoleController && claims.Role != RoleHost) ||
		claims.ExpiresAtMs <= 0 {
		return "", ErrInvalidVoucher
	}
	payload, err := json.Marshal(claims)
	if err != nil {
		return "", err
	}
	msg := make([]byte, len(voucherSignaturePrefix)+len(payload))
	copy(msg, voucherSignaturePrefix)
	copy(msg[len(voucherSignaturePrefix):], payload)
	sig := ed25519.Sign(priv, msg)
	payloadLen := base64.RawURLEncoding.EncodedLen(len(payload))
	sigLen := base64.RawURLEncoding.EncodedLen(len(sig))
	out := make([]byte, payloadLen+1+sigLen)
	base64.RawURLEncoding.Encode(out[:payloadLen], payload)
	out[payloadLen] = '.'
	base64.RawURLEncoding.Encode(out[payloadLen+1:], sig)
	return string(out), nil
}

func VerifyRelayVoucher(
	pub ed25519.PublicKey,
	token string,
	expectedSession string,
	expectedDevice string,
	expectedRole RelayRole,
	now time.Time,
) (VoucherClaims, error) {
	if len(pub) != ed25519.PublicKeySize {
		return VoucherClaims{}, ErrInvalidVoucher
	}
	payloadB64, sigB64, ok := strings.Cut(token, ".")
	if !ok || strings.IndexByte(sigB64, '.') >= 0 {
		return VoucherClaims{}, ErrInvalidVoucher
	}
	payload, err := base64.RawURLEncoding.DecodeString(payloadB64)
	if err != nil {
		return VoucherClaims{}, ErrInvalidVoucher
	}
	sig, err := base64.RawURLEncoding.DecodeString(sigB64)
	if err != nil || len(sig) != ed25519.SignatureSize {
		return VoucherClaims{}, ErrInvalidVoucher
	}
	msg := make([]byte, len(voucherSignaturePrefix)+len(payload))
	copy(msg, voucherSignaturePrefix)
	copy(msg[len(voucherSignaturePrefix):], payload)
	if !ed25519.Verify(pub, msg, sig) {
		return VoucherClaims{}, ErrInvalidVoucher
	}
	var claims VoucherClaims
	if err := json.Unmarshal(payload, &claims); err != nil {
		return VoucherClaims{}, ErrInvalidVoucher
	}
	if claims.TokenID == "" ||
		claims.SessionID != expectedSession ||
		claims.DeviceID != expectedDevice ||
		claims.Role != expectedRole {
		return VoucherClaims{}, ErrVoucherMismatch
	}
	if now.UnixMilli() > claims.ExpiresAtMs {
		return VoucherClaims{}, ErrVoucherExpired
	}
	return claims, nil
}
