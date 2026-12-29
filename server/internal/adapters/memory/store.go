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

type Store struct {
	leaseMu sync.RWMutex
	leases  map[string]domain.DeviceLease

	sessionMu     sync.RWMutex
	sessions      map[string]domain.SessionRecord // pending and active only
	pending       map[string]struct{}             // subset of sessions with StatusPending
	byDevice      map[string]map[string]struct{}  // deviceID -> live session IDs
	activeCount   int
	recentEnded   map[string]domain.SessionRecord
	endedOrder    []string
	nextEnded     int
	retiredIDs    map[string]struct{}
	retiredOrder  []string
	nextRetired   int
	maxRetiredIDs int

	voucherMu sync.RWMutex
	vouchers  map[string]domain.RelayVoucher

	dedup dedupTable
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
		pending:       make(map[string]struct{}),
		byDevice:      make(map[string]map[string]struct{}),
		recentEnded:   make(map[string]domain.SessionRecord),
		retiredIDs:    make(map[string]struct{}),
		maxRetiredIDs: maxRetired,
		vouchers:      make(map[string]domain.RelayVoucher),
	}
}

func (s *Store) UpsertLease(_ context.Context, lease domain.DeviceLease) error {
	s.leaseMu.Lock()
	s.leases[lease.DeviceID] = lease
	s.leaseMu.Unlock()
	return nil
}

func (s *Store) GetLease(_ context.Context, deviceID string) (domain.DeviceLease, bool, error) {
	s.leaseMu.RLock()
	l, ok := s.leases[deviceID]
	s.leaseMu.RUnlock()
	return l, ok, nil
}

func (s *Store) DeleteLease(_ context.Context, deviceID string) error {
	s.leaseMu.Lock()
	delete(s.leases, deviceID)
	s.leaseMu.Unlock()
	s.dedup.deleteDevice(deviceID)
	return nil
}

func (s *Store) DeleteExpiredLeases(_ context.Context, now time.Time) (int, error) {
	s.leaseMu.Lock()
	removed := 0
	for id, lease := range s.leases {
		if !lease.IsActive(now) {
			delete(s.leases, id)
			removed++
		}
	}
	s.leaseMu.Unlock()
	return removed, nil
}

func (s *Store) CountActiveLeases(_ context.Context, now time.Time) (int, error) {
	s.leaseMu.RLock()
	count := 0
	for _, lease := range s.leases {
		if lease.IsActive(now) {
			count++
		}
	}
	s.leaseMu.RUnlock()
	return count, nil
}

func (s *Store) addDeviceIndexLocked(deviceID, sessionID string) {
	if deviceID == "" {
		return
	}
	set, ok := s.byDevice[deviceID]
	if !ok {
		set = make(map[string]struct{}, 2)
		s.byDevice[deviceID] = set
	}
	set[sessionID] = struct{}{}
}

func (s *Store) removeDeviceIndexLocked(deviceID, sessionID string) {
	if deviceID == "" {
		return
	}
	if set, ok := s.byDevice[deviceID]; ok {
		delete(set, sessionID)
		if len(set) == 0 {
			delete(s.byDevice, deviceID)
		}
	}
}

func (s *Store) putLiveLocked(rec domain.SessionRecord) {
	id := rec.SessionID
	if prev, existed := s.sessions[id]; existed {
		if prev.Status == domain.StatusActive && rec.Status != domain.StatusActive {
			s.activeCount--
		} else if prev.Status != domain.StatusActive && rec.Status == domain.StatusActive {
			s.activeCount++
		}
		if prev.Status == domain.StatusPending && rec.Status != domain.StatusPending {
			delete(s.pending, id)
		} else if prev.Status != domain.StatusPending && rec.Status == domain.StatusPending {
			s.pending[id] = struct{}{}
		}
		if prev.CallerID != rec.CallerID {
			s.removeDeviceIndexLocked(prev.CallerID, id)
			s.addDeviceIndexLocked(rec.CallerID, id)
		}
		if prev.CalleeID != rec.CalleeID {
			s.removeDeviceIndexLocked(prev.CalleeID, id)
			s.addDeviceIndexLocked(rec.CalleeID, id)
		}
	} else {
		if rec.Status == domain.StatusActive {
			s.activeCount++
		} else if rec.Status == domain.StatusPending {
			s.pending[id] = struct{}{}
		}
		s.addDeviceIndexLocked(rec.CallerID, id)
		if rec.CalleeID != rec.CallerID {
			s.addDeviceIndexLocked(rec.CalleeID, id)
		}
	}
	s.sessions[id] = rec
}

// finishLocked removes terminal records from the live sweep immediately.
// Keep recent details for late responses and retain retired IDs in a bounded
// FIFO ring so long-running signal servers never grow memory unboundedly.
func (s *Store) finishLocked(rec domain.SessionRecord) {
	if prev, existed := s.sessions[rec.SessionID]; existed {
		delete(s.sessions, rec.SessionID)
		delete(s.pending, rec.SessionID)
		if prev.Status == domain.StatusActive {
			s.activeCount--
		}
		s.removeDeviceIndexLocked(prev.CallerID, rec.SessionID)
		if prev.CalleeID != prev.CallerID {
			s.removeDeviceIndexLocked(prev.CalleeID, rec.SessionID)
		}
	}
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
	s.sessionMu.RLock()
	n := len(s.retiredIDs)
	s.sessionMu.RUnlock()
	return n
}

// CleanupExpired prunes expired/redeemed vouchers, expired message dedup entries,
// and expired device leases to bound long-running memory usage.
func (s *Store) CleanupExpired(_ context.Context, now time.Time) (removedVouchers, removedDedup int) {
	s.voucherMu.Lock()
	for token, v := range s.vouchers {
		if v.Redeemed || !now.Before(v.ExpiresAt) {
			delete(s.vouchers, token)
			removedVouchers++
		}
	}
	s.voucherMu.Unlock()

	removedDedup = s.dedup.cleanup(now)

	s.leaseMu.Lock()
	for id, lease := range s.leases {
		if !lease.IsActive(now) {
			delete(s.leases, id)
		}
	}
	s.leaseMu.Unlock()
	return removedVouchers, removedDedup
}

func (s *Store) CreateSession(_ context.Context, session domain.SessionRecord) error {
	s.sessionMu.Lock()
	defer s.sessionMu.Unlock()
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
		s.putLiveLocked(session)
	}
	return nil
}

func (s *Store) GetSession(_ context.Context, sessionID string) (domain.SessionRecord, bool, error) {
	s.sessionMu.RLock()
	rec, ok := s.sessions[sessionID]
	if !ok {
		rec, ok = s.recentEnded[sessionID]
	}
	s.sessionMu.RUnlock()
	return rec, ok, nil
}

func (s *Store) UpdateSession(_ context.Context, session domain.SessionRecord) error {
	s.sessionMu.Lock()
	defer s.sessionMu.Unlock()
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
		s.putLiveLocked(session)
	}
	return nil
}

// TransitionSession atomically reads, mutates, and persists a session under sessionMu.
// It returns the resulting record, its status prior to fn, and any error returned by fn.
func (s *Store) TransitionSession(
	_ context.Context,
	sessionID string,
	fn func(*domain.SessionRecord) error,
) (domain.SessionRecord, domain.SessionStatus, error) {
	s.sessionMu.Lock()
	defer s.sessionMu.Unlock()

	if rec, live := s.sessions[sessionID]; live {
		prevStatus := rec.Status
		err := fn(&rec)
		if err != nil {
			if rec.Status == domain.StatusEnded {
				s.finishLocked(rec)
			}
			return rec, prevStatus, err
		}
		if rec.Status == domain.StatusEnded {
			s.finishLocked(rec)
		} else {
			s.putLiveLocked(rec)
		}
		return rec, prevStatus, nil
	}

	if rec, ended := s.recentEnded[sessionID]; ended {
		prevStatus := rec.Status
		err := fn(&rec)
		if err != nil {
			return rec, prevStatus, err
		}
		if rec.Status != domain.StatusEnded {
			return rec, prevStatus, domain.ErrSessionExpired
		}
		return rec, prevStatus, nil
	}
	return domain.SessionRecord{}, "", domain.ErrSessionNotFound
}

func (s *Store) EndSessionsForDevice(_ context.Context, deviceID string) ([]domain.SessionRecord, error) {
	s.sessionMu.Lock()
	defer s.sessionMu.Unlock()
	ids := s.byDevice[deviceID]
	if len(ids) == 0 {
		return nil, nil
	}
	ended := make([]domain.SessionRecord, 0, len(ids))
	for id := range ids {
		if rec, ok := s.sessions[id]; ok {
			rec.Status = domain.StatusEnded
			ended = append(ended, rec)
		}
	}
	for _, rec := range ended {
		s.finishLocked(rec)
	}
	return ended, nil
}

func (s *Store) ExpirePendingSessions(_ context.Context, now time.Time) ([]domain.SessionRecord, error) {
	// Fast read-only check avoids taking a write lock when no pending sessions are expired.
	s.sessionMu.RLock()
	hasExpired := false
	for id := range s.pending {
		if rec, ok := s.sessions[id]; ok && !now.Before(rec.ExpiresAt) {
			hasExpired = true
			break
		}
	}
	s.sessionMu.RUnlock()
	if !hasExpired {
		return nil, nil
	}

	s.sessionMu.Lock()
	defer s.sessionMu.Unlock()
	var expired []domain.SessionRecord
	for id := range s.pending {
		rec, ok := s.sessions[id]
		if !ok {
			delete(s.pending, id)
			continue
		}
		if !now.Before(rec.ExpiresAt) {
			rec.Status = domain.StatusEnded
			expired = append(expired, rec)
		}
	}
	for _, rec := range expired {
		s.finishLocked(rec)
	}
	return expired, nil
}

func (s *Store) CountActiveSessions(_ context.Context) (int, error) {
	s.sessionMu.RLock()
	count := s.activeCount
	s.sessionMu.RUnlock()
	return count, nil
}

func (s *Store) MarkMessageSeen(_ context.Context, deviceID, messageID string, now time.Time, ttl time.Duration) (bool, error) {
	return s.dedup.markSeen(deviceID, messageID, now, ttl), nil
}

func (s *Store) SaveVoucher(_ context.Context, voucher domain.RelayVoucher) error {
	s.voucherMu.Lock()
	s.vouchers[voucher.Token] = voucher
	s.voucherMu.Unlock()
	return nil
}

func (s *Store) RedeemVoucher(_ context.Context, token, sessionID, deviceID string, role domain.RelayRole, now time.Time) error {
	s.voucherMu.Lock()
	defer s.voucherMu.Unlock()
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
	s.voucherMu.RLock()
	count := 0
	for _, v := range s.vouchers {
		if !v.Redeemed && now.Before(v.ExpiresAt) {
			count++
		}
	}
	s.voucherMu.RUnlock()
	return count, nil
}
