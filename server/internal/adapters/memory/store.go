package memory

import (
	"context"
	"sync"
	"time"

	"github.com/luoqingciya/NovaDesk/server/internal/domain"
)

const maxDedupEntriesPerDevice = 512

type dedupEntry struct {
	id        string
	expiresAt time.Time
}

type Store struct {
	mu       sync.RWMutex
	leases   map[string]domain.DeviceLease
	sessions map[string]domain.SessionRecord
	vouchers map[string]domain.RelayVoucher
	seenMsgs map[string][]dedupEntry
}

func NewStore() *Store {
	return &Store{
		leases:   make(map[string]domain.DeviceLease),
		sessions: make(map[string]domain.SessionRecord),
		vouchers: make(map[string]domain.RelayVoucher),
		seenMsgs: make(map[string][]dedupEntry),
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

func (s *Store) DeleteLease(_ context.Context, deviceID string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	delete(s.leases, deviceID)
	delete(s.seenMsgs, deviceID)
	return nil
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
	if _, exists := s.sessions[session.SessionID]; exists {
		return domain.ErrDuplicateSession
	}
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

func (s *Store) EndSessionsForDevice(_ context.Context, deviceID string) ([]domain.SessionRecord, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	var ended []domain.SessionRecord
	for sid, rec := range s.sessions {
		if rec.Status == domain.StatusEnded {
			continue
		}
		if rec.CallerID == deviceID || rec.CalleeID == deviceID {
			rec.Status = domain.StatusEnded
			s.sessions[sid] = rec
			ended = append(ended, rec)
		}
	}
	return ended, nil
}

func (s *Store) ExpirePendingSessions(_ context.Context, now time.Time) ([]domain.SessionRecord, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	var expired []domain.SessionRecord
	for sid, rec := range s.sessions {
		if rec.Status == domain.StatusPending && !now.Before(rec.ExpiresAt) {
			rec.Status = domain.StatusEnded
			s.sessions[sid] = rec
			expired = append(expired, rec)
		}
	}
	return expired, nil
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

func (s *Store) MarkMessageSeen(_ context.Context, deviceID, messageID string, now time.Time, ttl time.Duration) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	entries := s.seenMsgs[deviceID]
	kept := entries[:0]
	for _, entry := range entries {
		if now.Before(entry.expiresAt) {
			kept = append(kept, entry)
		}
	}
	for _, entry := range kept {
		if entry.id == messageID {
			s.seenMsgs[deviceID] = kept
			return true, nil
		}
	}
	if len(kept) >= maxDedupEntriesPerDevice {
		kept = kept[len(kept)-maxDedupEntriesPerDevice+1:]
	}
	kept = append(kept, dedupEntry{id: messageID, expiresAt: now.Add(ttl)})
	s.seenMsgs[deviceID] = kept
	return false, nil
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
