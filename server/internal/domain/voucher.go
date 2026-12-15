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
	buf := make([]byte, 16)
	if _, err := rand.Read(buf); err != nil {
		return "", err
	}
	return hex.EncodeToString(buf), nil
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
	msg := append([]byte(voucherSignaturePrefix), payload...)
	sig := ed25519.Sign(priv, msg)
	return base64.RawURLEncoding.EncodeToString(payload) + "." + base64.RawURLEncoding.EncodeToString(sig), nil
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
	parts := strings.Split(token, ".")
	if len(parts) != 2 {
		return VoucherClaims{}, ErrInvalidVoucher
	}
	payload, err := base64.RawURLEncoding.DecodeString(parts[0])
	if err != nil {
		return VoucherClaims{}, ErrInvalidVoucher
	}
	sig, err := base64.RawURLEncoding.DecodeString(parts[1])
	if err != nil || len(sig) != ed25519.SignatureSize {
		return VoucherClaims{}, ErrInvalidVoucher
	}
	msg := append([]byte(voucherSignaturePrefix), payload...)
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
