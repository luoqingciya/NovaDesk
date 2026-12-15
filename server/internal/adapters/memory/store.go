package memory

import (
	"context"
	"sync"
	"time"

	"github.com/luoqingciya/NovaDesk/server/internal/domain"
)

type Store struct {
	mu       sync.RWMutex
	leases   map[string]domain.DeviceLease
	sessions map[string]domain.SessionRecord
	vouchers map[string]domain.RelayVoucher
}

func NewStore() *Store {
	return &Store{
		leases:   make(map[string]domain.DeviceLease),
		sessions: make(map[string]domain.SessionRecord),
		vouchers: make(map[string]domain.RelayVoucher),
	}
}

func (s *Store) UpsertLease(_ context.Context, lease domain.DeviceLease) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.leases[lease.DeviceID] = lease
	return nil
}

func (s *Store) GetLease(_ context.Context, deviceID string) (domain.DeviceLease, bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	l, ok := s.leases[deviceID]
	return l, ok, nil
}

func (s *Store) DeleteExpiredLeases(_ context.Context, now time.Time) (int, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	removed := 0
	for id, lease := range s.leases {
		if !lease.IsActive(now) {
			delete(s.leases, id)
			removed++
		}
	}
	return removed, nil
}

func (s *Store) CountActiveLeases(_ context.Context, now time.Time) (int, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	count := 0
	for _, lease := range s.leases {
		if lease.IsActive(now) {
			count++
		}
	}
	return count, nil
}

func (s *Store) CreateSession(_ context.Context, session domain.SessionRecord) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.sessions[session.SessionID] = session
	return nil
}

func (s *Store) GetSession(_ context.Context, sessionID string) (domain.SessionRecord, bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	rec, ok := s.sessions[sessionID]
	return rec, ok, nil
}

func (s *Store) UpdateSession(_ context.Context, session domain.SessionRecord) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if _, ok := s.sessions[session.SessionID]; !ok {
		return domain.ErrSessionNotFound
	}
	s.sessions[session.SessionID] = session
	return nil
}

func (s *Store) CountActiveSessions(_ context.Context) (int, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	count := 0
	for _, rec := range s.sessions {
		if rec.Status == domain.StatusActive {
			count++
		}
	}
	return count, nil
}

func (s *Store) SaveVoucher(_ context.Context, voucher domain.RelayVoucher) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.vouchers[voucher.Token] = voucher
	return nil
}

func (s *Store) RedeemVoucher(_ context.Context, token, sessionID, deviceID string, role domain.RelayRole, now time.Time) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	v, ok := s.vouchers[token]
	if !ok {
		return domain.ErrVoucherNotFound
	}
	if err := v.Redeem(sessionID, deviceID, role, now); err != nil {
		return err
	}
	s.vouchers[token] = v
	return nil
}

func (s *Store) CountPendingVouchers(_ context.Context, now time.Time) (int, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	count := 0
	for _, v := range s.vouchers {
		if !v.Redeemed && now.Before(v.ExpiresAt) {
			count++
		}
	}
	return count, nil
}
