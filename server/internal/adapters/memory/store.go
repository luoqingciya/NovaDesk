package memory

import (
	"context"
	"sync"
	"time"

	"github.com/luoqingciya/NovaDesk/server/internal/domain"
)

const maxDedupEntriesPerDevice = 512
const maxRecentEnded = 1024
const defaultMaxRetiredIDs = 262144

type dedupEntry struct {
	id        string
	expiresAt time.Time
}

type Store struct {
	mu            sync.RWMutex
	leases        map[string]domain.DeviceLease
	sessions      map[string]domain.SessionRecord // pending and active only
	recentEnded   map[string]domain.SessionRecord
	endedOrder    []string
	nextEnded     int
	retiredIDs    map[string]struct{}
	retiredOrder  []string
	nextRetired   int
	maxRetiredIDs int
	vouchers      map[string]domain.RelayVoucher
	seenMsgs      map[string][]dedupEntry
}

func NewStore() *Store {
	return NewStoreWithMaxRetired(defaultMaxRetiredIDs)
}

func NewStoreWithMaxRetired(maxRetired int) *Store {
	if maxRetired <= 0 {
		maxRetired = defaultMaxRetiredIDs
	}
	return &Store{
		leases:        make(map[string]domain.DeviceLease),
		sessions:      make(map[string]domain.SessionRecord),
		recentEnded:   make(map[string]domain.SessionRecord),
		retiredIDs:    make(map[string]struct{}),
		maxRetiredIDs: maxRetired,
		vouchers:      make(map[string]domain.RelayVoucher),
		seenMsgs:      make(map[string][]dedupEntry),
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

// finishLocked removes terminal records from the live sweep immediately.
// Keep recent details for late responses and retain retired IDs in a bounded
// FIFO ring so long-running signal servers never grow memory unboundedly.
func (s *Store) finishLocked(rec domain.SessionRecord) {
	delete(s.sessions, rec.SessionID)
	rec.Status = domain.StatusEnded
	if len(s.endedOrder) < maxRecentEnded {
		s.endedOrder = append(s.endedOrder, rec.SessionID)
	} else {
		oldest := s.endedOrder[s.nextEnded]
		delete(s.recentEnded, oldest)
		s.retireIDLocked(oldest)
		s.endedOrder[s.nextEnded] = rec.SessionID
		s.nextEnded = (s.nextEnded + 1) % maxRecentEnded
	}
	s.recentEnded[rec.SessionID] = rec
}

func (s *Store) retireIDLocked(id string) {
	if _, exists := s.retiredIDs[id]; exists {
		return
	}
	if len(s.retiredOrder) < s.maxRetiredIDs {
		s.retiredOrder = append(s.retiredOrder, id)
	} else {
		evicted := s.retiredOrder[s.nextRetired]
		delete(s.retiredIDs, evicted)
		s.retiredOrder[s.nextRetired] = id
		s.nextRetired = (s.nextRetired + 1) % s.maxRetiredIDs
	}
	s.retiredIDs[id] = struct{}{}
}

// RetiredSessionCount returns the number of retired session IDs currently tracked.
func (s *Store) RetiredSessionCount() int {
	s.mu.RLock()
	defer s.mu.RUnlock()
	return len(s.retiredIDs)
}

// CleanupExpired prunes expired/redeemed vouchers, expired message dedup entries,
// and expired device leases to bound long-running memory usage.
func (s *Store) CleanupExpired(_ context.Context, now time.Time) (removedVouchers, removedDedup int) {
	s.mu.Lock()
	defer s.mu.Unlock()
	for token, v := range s.vouchers {
		if v.Redeemed || !now.Before(v.ExpiresAt) {
			delete(s.vouchers, token)
			removedVouchers++
		}
	}
	for devID, entries := range s.seenMsgs {
		kept := entries[:0]
		for _, entry := range entries {
			if now.Before(entry.expiresAt) {
				kept = append(kept, entry)
			} else {
				removedDedup++
			}
		}
		if len(kept) == 0 {
			delete(s.seenMsgs, devID)
		} else {
			s.seenMsgs[devID] = kept
		}
	}
	for id, lease := range s.leases {
		if !lease.IsActive(now) {
			delete(s.leases, id)
		}
	}
	return removedVouchers, removedDedup
}

func (s *Store) CreateSession(_ context.Context, session domain.SessionRecord) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	id := session.SessionID
	_, live := s.sessions[id]
	_, recent := s.recentEnded[id]
	_, retired := s.retiredIDs[id]
	if live || recent || retired {
		return domain.ErrDuplicateSession
	}
	if session.Status == domain.StatusEnded {
		s.finishLocked(session)
	} else {
		s.sessions[id] = session
	}
	return nil
}

func (s *Store) GetSession(_ context.Context, sessionID string) (domain.SessionRecord, bool, error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	rec, ok := s.sessions[sessionID]
	if !ok {
		rec, ok = s.recentEnded[sessionID]
	}
	return rec, ok, nil
}

func (s *Store) UpdateSession(_ context.Context, session domain.SessionRecord) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if _, ok := s.sessions[session.SessionID]; !ok {
		if _, ended := s.recentEnded[session.SessionID]; ended {
			if session.Status == domain.StatusEnded {
				return nil
			}
			return domain.ErrSessionExpired
		}
		return domain.ErrSessionNotFound
	}
	if session.Status == domain.StatusEnded {
		s.finishLocked(session)
	} else {
		s.sessions[session.SessionID] = session
	}
	return nil
}

func (s *Store) EndSessionsForDevice(_ context.Context, deviceID string) ([]domain.SessionRecord, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	var ended []domain.SessionRecord
	for _, rec := range s.sessions {
		if rec.CallerID == deviceID || rec.CalleeID == deviceID {
			rec.Status = domain.StatusEnded
			s.finishLocked(rec)
			ended = append(ended, rec)
		}
	}
	return ended, nil
}

func (s *Store) ExpirePendingSessions(_ context.Context, now time.Time) ([]domain.SessionRecord, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	var expired []domain.SessionRecord
	for _, rec := range s.sessions {
		if rec.Status == domain.StatusPending && !now.Before(rec.ExpiresAt) {
			rec.Status = domain.StatusEnded
			s.finishLocked(rec)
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
