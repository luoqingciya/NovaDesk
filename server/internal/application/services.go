package application

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"strings"
	"sync"
	"time"

	"github.com/luoqingciya/NovaDesk/server/internal/domain"
)

const DefaultMessageDedupTTL = 5 * time.Minute

type LeaseStore interface {
	UpsertLease(ctx context.Context, lease domain.DeviceLease) error
	GetLease(ctx context.Context, deviceID string) (domain.DeviceLease, bool, error)
	DeleteLease(ctx context.Context, deviceID string) error
	DeleteExpiredLeases(ctx context.Context, now time.Time) (int, error)
	CountActiveLeases(ctx context.Context, now time.Time) (int, error)
}

type SessionStore interface {
	CreateSession(ctx context.Context, session domain.SessionRecord) error
	GetSession(ctx context.Context, sessionID string) (domain.SessionRecord, bool, error)
	UpdateSession(ctx context.Context, session domain.SessionRecord) error
	EndSessionsForDevice(ctx context.Context, deviceID string) ([]domain.SessionRecord, error)
	ExpirePendingSessions(ctx context.Context, now time.Time) ([]domain.SessionRecord, error)
	CountActiveSessions(ctx context.Context) (int, error)
}

type MessageDedupStore interface {
	MarkMessageSeen(ctx context.Context, deviceID, messageID string, now time.Time, ttl time.Duration) (bool, error)
}

type VoucherStore interface {
	SaveVoucher(ctx context.Context, voucher domain.RelayVoucher) error
	RedeemVoucher(ctx context.Context, token, sessionID, deviceID string, role domain.RelayRole, now time.Time) error
	CountPendingVouchers(ctx context.Context, now time.Time) (int, error)
}

type SignalService struct {
	leases    LeaseStore
	sessions  SessionStore
	dedup     MessageDedupStore
	leaseTTL  time.Duration
	now       func() time.Time
	sessionMu sync.Mutex
}

func NewSignalService(leases LeaseStore, sessions SessionStore, leaseTTL time.Duration) *SignalService {
	if leaseTTL <= 0 {
		leaseTTL = 60 * time.Second
	}
	var dedup MessageDedupStore
	if d, ok := leases.(MessageDedupStore); ok {
		dedup = d
	}
	return &SignalService{
		leases:   leases,
		sessions: sessions,
		dedup:    dedup,
		leaseTTL: leaseTTL,
		now:      time.Now,
	}
}

func (s *SignalService) WithDedupStore(dedup MessageDedupStore) *SignalService {
	s.dedup = dedup
	return s
}

func (s *SignalService) Register(ctx context.Context, deviceID string, pubKey []byte, caps domain.DeviceCapabilities) (domain.DeviceLease, error) {
	if err := domain.ValidateDeviceID(deviceID); err != nil {
		return domain.DeviceLease{}, err
	}
	if len(pubKey) != ed25519.PublicKeySize {
		return domain.DeviceLease{}, domain.ErrInvalidSignature
	}
	if caps.Platform == "android" {
		caps.CanHost = false
	}
	now := s.now()
	if existing, ok, err := s.leases.GetLease(ctx, deviceID); err != nil {
		return domain.DeviceLease{}, err
	} else if ok && existing.IsActive(now) && !bytes.Equal(existing.PublicKey, pubKey) {
		return domain.DeviceLease{}, domain.ErrDeviceKeyMismatch
	}
	lease := domain.DeviceLease{
		DeviceID:     deviceID,
		PublicKey:    append([]byte(nil), pubKey...),
		Capabilities: caps,
		RegisteredAt: now,
		ExpiresAt:    now.Add(s.leaseTTL),
	}
	if err := s.leases.UpsertLease(ctx, lease); err != nil {
		return domain.DeviceLease{}, err
	}
	return lease, nil
}

func (s *SignalService) RegisterWithProof(ctx context.Context, deviceID string, pubKey, sig []byte, nonce string, caps domain.DeviceCapabilities) (domain.DeviceLease, error) {
	if err := domain.ValidateDeviceID(deviceID); err != nil {
		return domain.DeviceLease{}, err
	}
	if err := domain.VerifyRegisterProof(pubKey, sig, deviceID, nonce); err != nil {
		return domain.DeviceLease{}, err
	}
	return s.Register(ctx, deviceID, pubKey, caps)
}

func (s *SignalService) Unregister(ctx context.Context, deviceID string) ([]domain.SessionRecord, error) {
	if err := s.leases.DeleteLease(ctx, deviceID); err != nil {
		return nil, err
	}
	return s.sessions.EndSessionsForDevice(ctx, deviceID)
}

func (s *SignalService) CheckDuplicateMessage(ctx context.Context, deviceID, messageID string) error {
	if s.dedup == nil || strings.TrimSpace(messageID) == "" {
		return nil
	}
	seen, err := s.dedup.MarkMessageSeen(ctx, deviceID, messageID, s.now(), DefaultMessageDedupTTL)
	if err != nil {
		return err
	}
	if seen {
		return domain.ErrDuplicateMessage
	}
	return nil
}

func (s *SignalService) Heartbeat(ctx context.Context, deviceID string) (domain.DeviceLease, error) {
	if err := domain.ValidateDeviceID(deviceID); err != nil {
		return domain.DeviceLease{}, err
	}
	lease, ok, err := s.leases.GetLease(ctx, deviceID)
	if err != nil {
		return domain.DeviceLease{}, err
	}
	now := s.now()
	if !ok || !lease.IsActive(now) {
		return domain.DeviceLease{}, domain.ErrDeviceOffline
	}
	lease.ExpiresAt = now.Add(s.leaseTTL)
	if err := s.leases.UpsertLease(ctx, lease); err != nil {
		return domain.DeviceLease{}, err
	}
	return lease, nil
}

func (s *SignalService) ForwardCall(ctx context.Context, sessionID, callerID, calleeID string, requested domain.SessionScope, ttl time.Duration) (domain.SessionRecord, error) {
	if strings.TrimSpace(sessionID) == "" || len(sessionID) > 64 {
		return domain.SessionRecord{}, domain.ErrInvalidSessionID
	}
	if err := domain.ValidateDeviceID(callerID); err != nil {
		return domain.SessionRecord{}, err
	}
	if err := domain.ValidateDeviceID(calleeID); err != nil {
		return domain.SessionRecord{}, err
	}
	if callerID == calleeID {
		return domain.SessionRecord{}, domain.ErrSelfCallNotAllowed
	}
	now := s.now()
	callerLease, ok, err := s.leases.GetLease(ctx, callerID)
	if err != nil {
		return domain.SessionRecord{}, err
	}
	if !ok || !callerLease.IsActive(now) {
		return domain.SessionRecord{}, domain.ErrDeviceOffline
	}
	calleeLease, ok, err := s.leases.GetLease(ctx, calleeID)
	if err != nil {
		return domain.SessionRecord{}, err
	}
	if !ok || !calleeLease.IsActive(now) {
		return domain.SessionRecord{}, domain.ErrDeviceOffline
	}
	if !calleeLease.CanHost() {
		return domain.SessionRecord{}, domain.ErrHostingNotSupported
	}
	if ttl <= 0 {
		ttl = 30 * time.Second
	}
	rec := domain.SessionRecord{
		SessionID:      sessionID,
		CallerID:       callerID,
		CalleeID:       calleeID,
		RequestedScope: requested,
		Status:         domain.StatusPending,
		CreatedAt:      now,
		ExpiresAt:      now.Add(ttl),
	}
	if err := s.sessions.CreateSession(ctx, rec); err != nil {
		return domain.SessionRecord{}, err
	}
	return rec, nil
}

func (s *SignalService) RespondCall(ctx context.Context, sessionID, actorID string, decision domain.CallDecision, granted domain.SessionScope) (domain.SessionRecord, error) {
	s.sessionMu.Lock()
	defer s.sessionMu.Unlock()
	rec, ok, err := s.sessions.GetSession(ctx, sessionID)
	if err != nil {
		return domain.SessionRecord{}, err
	}
	if !ok {
		return domain.SessionRecord{}, domain.ErrSessionNotFound
	}
	if actorID != "" && rec.CalleeID != actorID {
		return domain.SessionRecord{}, domain.ErrUnauthorized
	}
	if rec.Status != domain.StatusPending {
		return domain.SessionRecord{}, domain.ErrSessionExpired
	}
	if err := rec.ApplyDecision(decision, granted, s.now()); err != nil {
		_ = s.sessions.UpdateSession(ctx, rec)
		return domain.SessionRecord{}, err
	}
	if err := s.sessions.UpdateSession(ctx, rec); err != nil {
		return domain.SessionRecord{}, err
	}
	return rec, nil
}

func (s *SignalService) EndSession(ctx context.Context, sessionID, actorID string) (domain.SessionRecord, error) {
	s.sessionMu.Lock()
	defer s.sessionMu.Unlock()
	rec, ok, err := s.sessions.GetSession(ctx, sessionID)
	if err != nil {
		return domain.SessionRecord{}, err
	}
	if !ok {
		return domain.SessionRecord{}, domain.ErrSessionNotFound
	}
	if actorID != "" && rec.CallerID != actorID && rec.CalleeID != actorID {
		return domain.SessionRecord{}, domain.ErrUnauthorized
	}
	rec.Status = domain.StatusEnded
	if err := s.sessions.UpdateSession(ctx, rec); err != nil {
		return domain.SessionRecord{}, err
	}
	return rec, nil
}

func (s *SignalService) ExpirePendingSessions(ctx context.Context) ([]domain.SessionRecord, error) {
	s.sessionMu.Lock()
	defer s.sessionMu.Unlock()
	return s.sessions.ExpirePendingSessions(ctx, s.now())
}

func (s *SignalService) GetLease(ctx context.Context, deviceID string) (domain.DeviceLease, bool, error) {
	return s.leases.GetLease(ctx, deviceID)
}

func (s *SignalService) GetSession(ctx context.Context, sessionID string) (domain.SessionRecord, bool, error) {
	return s.sessions.GetSession(ctx, sessionID)
}

func (s *SignalService) Stats(ctx context.Context) (activeLeases int, activeSessions int, err error) {
	now := s.now()
	if _, err = s.leases.DeleteExpiredLeases(ctx, now); err != nil {
		return 0, 0, err
	}
	activeLeases, err = s.leases.CountActiveLeases(ctx, now)
	if err != nil {
		return 0, 0, err
	}
	activeSessions, err = s.sessions.CountActiveSessions(ctx)
	return activeLeases, activeSessions, err
}

func (s *SignalService) LeaseTTL() time.Duration {
	return s.leaseTTL
}

func (s *SignalService) Now() time.Time {
	return s.now()
}

type RelayService struct {
	vouchers VoucherStore
	now      func() time.Time
}

func NewRelayService(vouchers VoucherStore) *RelayService {
	return &RelayService{
		vouchers: vouchers,
		now:      time.Now,
	}
}

func (r *RelayService) IssueVoucher(ctx context.Context, token, sessionID, deviceID string, role domain.RelayRole, ttl time.Duration) (domain.RelayVoucher, error) {
	if strings.TrimSpace(token) == "" || strings.TrimSpace(sessionID) == "" {
		return domain.RelayVoucher{}, domain.ErrInvalidSessionID
	}
	if err := domain.ValidateDeviceID(deviceID); err != nil {
		return domain.RelayVoucher{}, err
	}
	if ttl <= 0 {
		ttl = 30 * time.Second
	}
	v := domain.RelayVoucher{
		Token:     token,
		SessionID: sessionID,
		DeviceID:  deviceID,
		Role:      role,
		ExpiresAt: r.now().Add(ttl),
	}
	if err := r.vouchers.SaveVoucher(ctx, v); err != nil {
		return domain.RelayVoucher{}, err
	}
	return v, nil
}

func (r *RelayService) RedeemVoucher(ctx context.Context, token, sessionID, deviceID string, role domain.RelayRole) error {
	return r.vouchers.RedeemVoucher(ctx, token, sessionID, deviceID, role, r.now())
}

func (r *RelayService) PendingVouchers(ctx context.Context) (int, error) {
	return r.vouchers.CountPendingVouchers(ctx, r.now())
}
