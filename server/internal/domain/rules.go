package domain

import (
	"crypto/ed25519"
	"errors"
	"time"
)

const RegisterTranscriptPrefix = "novadesk-register-v1:"

var (
	ErrInvalidDeviceID     = errors.New("invalid device id")
	ErrInvalidSessionID    = errors.New("invalid session id")
	ErrDeviceOffline       = errors.New("target device is offline")
	ErrHostingNotSupported = errors.New("target device does not support hosting")
	ErrSelfCallNotAllowed  = errors.New("cannot call self")
	ErrSessionNotFound     = errors.New("session not found")
	ErrSessionExpired      = errors.New("session expired")
	ErrScopeEscalation     = errors.New("cannot escalate granted scope beyond requested scope")
	ErrInvalidDecision     = errors.New("invalid call decision")
	ErrInvalidSignature    = errors.New("invalid registration proof signature")
	ErrDeviceKeyMismatch   = errors.New("device id bound to a different public key")
	ErrDuplicateMessage    = errors.New("duplicate message id")
	ErrDuplicateSession    = errors.New("duplicate session id")
	ErrUnauthorized        = errors.New("actor is not authorized for this session")
	ErrVoucherNotFound     = errors.New("relay voucher not found")
	ErrVoucherExpired      = errors.New("relay voucher expired")
	ErrVoucherUsed         = errors.New("relay voucher already redeemed")
	ErrVoucherMismatch     = errors.New("relay voucher does not match endpoint or role")
)

type SessionScope int

const (
	ScopeUnspecified SessionScope = iota
	ScopeViewOnly
	ScopeControl
)

type CallDecision int

const (
	DecisionUnspecified CallDecision = iota
	DecisionAcceptViewOnly
	DecisionAcceptControl
	DecisionReject
)

type SessionStatus string

const (
	StatusPending SessionStatus = "pending"
	StatusActive  SessionStatus = "active"
	StatusEnded   SessionStatus = "ended"
)

type RelayRole string

const (
	RoleController RelayRole = "controller"
	RoleHost       RelayRole = "host"
)

type DeviceCapabilities struct {
	CanControl bool
	CanHost    bool
	Platform   string
}

type DeviceLease struct {
	DeviceID     string
	PublicKey    []byte
	Capabilities DeviceCapabilities
	RegisteredAt time.Time
	ExpiresAt    time.Time
}

func ValidateDeviceID(id string) error {
	if len(id) < 4 || len(id) > 64 {
		return ErrInvalidDeviceID
	}
	for i := 0; i < len(id); i++ {
		c := id[i]
		isAlpha := (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z')
		isDigit := c >= '0' && c <= '9'
		if !isAlpha && !isDigit && c != '_' && c != '-' {
			return ErrInvalidDeviceID
		}
	}
	return nil
}

func RegisterTranscript(deviceID, nonce string) []byte {
	buf := make([]byte, 0, len(RegisterTranscriptPrefix)+len(deviceID)+1+len(nonce))
	buf = append(buf, RegisterTranscriptPrefix...)
	buf = append(buf, deviceID...)
	buf = append(buf, ':')
	buf = append(buf, nonce...)
	return buf
}

func VerifyRegisterProof(pubKey, sig []byte, deviceID, nonce string) error {
	if len(pubKey) != ed25519.PublicKeySize || len(sig) != ed25519.SignatureSize || nonce == "" {
		return ErrInvalidSignature
	}
	if !ed25519.Verify(ed25519.PublicKey(pubKey), RegisterTranscript(deviceID, nonce), sig) {
		return ErrInvalidSignature
	}
	return nil
}

func (l DeviceLease) IsActive(now time.Time) bool {
	return now.Before(l.ExpiresAt)
}

func (l DeviceLease) CanHost() bool {
	return l.Capabilities.CanHost && l.Capabilities.Platform != "android"
}

type SessionRecord struct {
	SessionID      string
	CallerID       string
	CalleeID       string
	RequestedScope SessionScope
	GrantedScope   SessionScope
	Status         SessionStatus
	CreatedAt      time.Time
	ExpiresAt      time.Time
}

func (s *SessionRecord) ApplyDecision(decision CallDecision, granted SessionScope, now time.Time) error {
	if now.After(s.ExpiresAt) {
		s.Status = StatusEnded
		return ErrSessionExpired
	}
	switch decision {
	case DecisionReject:
		if granted != ScopeUnspecified {
			return ErrInvalidDecision
		}
		s.Status = StatusEnded
		s.GrantedScope = ScopeUnspecified
		return nil
	case DecisionAcceptViewOnly:
		if granted == ScopeControl {
			return ErrScopeEscalation
		}
		s.Status = StatusActive
		s.GrantedScope = ScopeViewOnly
		return nil
	case DecisionAcceptControl:
		if granted == ScopeViewOnly {
			return ErrInvalidDecision
		}
		if s.RequestedScope == ScopeViewOnly {
			return ErrScopeEscalation
		}
		s.Status = StatusActive
		s.GrantedScope = ScopeControl
		return nil
	default:
		return ErrInvalidDecision
	}
}

type RelayVoucher struct {
	Token     string
	SessionID string
	DeviceID  string
	Role      RelayRole
	ExpiresAt time.Time
	Redeemed  bool
}

func (v *RelayVoucher) Redeem(sessionID, deviceID string, role RelayRole, now time.Time) error {
	if v.Redeemed {
		return ErrVoucherUsed
	}
	if now.After(v.ExpiresAt) {
		return ErrVoucherExpired
	}
	if v.SessionID != sessionID || v.DeviceID != deviceID || v.Role != role {
		return ErrVoucherMismatch
	}
	v.Redeemed = true
	return nil
}
