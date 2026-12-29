package memory

import (
	"sync"
	"time"
)

const numDedupShards = 32

type dedupEntry struct {
	id        string
	expiresAt time.Time
}

// dedupRing tracks up to maxDedupEntriesPerDevice recent message IDs for a single
// device in O(1) time without slice-head shifting leaks.
type dedupRing struct {
	entries []dedupEntry
	head    int
	count   int
	seen    map[string]time.Time
}

func newDedupRing() *dedupRing {
	return &dedupRing{
		entries: make([]dedupEntry, 16),
		seen:    make(map[string]time.Time, 16),
	}
}

func (r *dedupRing) popExpiredHead(now time.Time) {
	for r.count > 0 {
		e := r.entries[r.head]
		if now.Before(e.expiresAt) {
			break
		}
		if curExp, ok := r.seen[e.id]; ok && curExp.Equal(e.expiresAt) {
			delete(r.seen, e.id)
		}
		r.entries[r.head] = dedupEntry{}
		r.head = (r.head + 1) % len(r.entries)
		r.count--
	}
}

func (r *dedupRing) markSeen(messageID string, now time.Time, ttl time.Duration) bool {
	r.popExpiredHead(now)
	if exp, ok := r.seen[messageID]; ok && now.Before(exp) {
		return true
	}

	exp := now.Add(ttl)
	if r.count >= maxDedupEntriesPerDevice {
		oldest := r.entries[r.head]
		if curExp, ok := r.seen[oldest.id]; ok && curExp.Equal(oldest.expiresAt) {
			delete(r.seen, oldest.id)
		}
		r.entries[r.head] = dedupEntry{id: messageID, expiresAt: exp}
		r.head = (r.head + 1) % len(r.entries)
	} else {
		if r.count == len(r.entries) {
			newCap := len(r.entries) * 2
			if newCap > maxDedupEntriesPerDevice {
				newCap = maxDedupEntriesPerDevice
			}
			next := make([]dedupEntry, newCap)
			first := len(r.entries) - r.head
			if first > r.count {
				first = r.count
			}
			copy(next, r.entries[r.head:r.head+first])
			if first < r.count {
				copy(next[first:], r.entries[:r.count-first])
			}
			r.entries = next
			r.head = 0
		}
		tail := (r.head + r.count) % len(r.entries)
		r.entries[tail] = dedupEntry{id: messageID, expiresAt: exp}
		r.count++
	}
	r.seen[messageID] = exp
	return false
}

func (r *dedupRing) cleanup(now time.Time) (removed int, empty bool) {
	if r.count == 0 {
		return 0, true
	}
	n := len(r.entries)
	kept := 0
	for i := 0; i < r.count; i++ {
		idx := (r.head + i) % n
		e := r.entries[idx]
		if now.Before(e.expiresAt) {
			if kept != i {
				r.entries[(r.head+kept)%n] = e
				r.entries[idx] = dedupEntry{}
			}
			kept++
		} else {
			if curExp, ok := r.seen[e.id]; ok && curExp.Equal(e.expiresAt) {
				delete(r.seen, e.id)
			}
			r.entries[idx] = dedupEntry{}
			removed++
		}
	}
	r.count = kept
	if kept == 0 {
		r.head = 0
		return removed, true
	}
	return removed, false
}

type dedupShard struct {
	mu       sync.Mutex
	byDevice map[string]*dedupRing
}

type dedupTable struct {
	shards [numDedupShards]dedupShard
}

func dedupShardIndex(deviceID string) uint32 {
	var h uint32 = 2166136261
	for i := 0; i < len(deviceID); i++ {
		h ^= uint32(deviceID[i])
		h *= 16777619
	}
	return h & (numDedupShards - 1)
}

func (t *dedupTable) markSeen(deviceID, messageID string, now time.Time, ttl time.Duration) bool {
	sh := &t.shards[dedupShardIndex(deviceID)]
	sh.mu.Lock()
	defer sh.mu.Unlock()
	if sh.byDevice == nil {
		sh.byDevice = make(map[string]*dedupRing)
	}
	ring, ok := sh.byDevice[deviceID]
	if !ok {
		ring = newDedupRing()
		sh.byDevice[deviceID] = ring
	}
	return ring.markSeen(messageID, now, ttl)
}

func (t *dedupTable) deleteDevice(deviceID string) {
	sh := &t.shards[dedupShardIndex(deviceID)]
	sh.mu.Lock()
	delete(sh.byDevice, deviceID)
	sh.mu.Unlock()
}

func (t *dedupTable) cleanup(now time.Time) int {
	removed := 0
	for i := range t.shards {
		sh := &t.shards[i]
		sh.mu.Lock()
		for devID, ring := range sh.byDevice {
			r, empty := ring.cleanup(now)
			removed += r
			if empty {
				delete(sh.byDevice, devID)
			}
		}
		sh.mu.Unlock()
	}
	return removed
}
