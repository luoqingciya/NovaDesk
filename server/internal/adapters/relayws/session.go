package relayws

import (
	"errors"
	"time"

	"github.com/luoqingciya/NovaDesk/server/internal/domain"
)

type sessionPair struct {
	controller   *relayConn
	host         *relayConn
	readyCh      chan struct{}
	bothAuthedCh chan struct{}
	closedCh     chan struct{}
	ctrlAuthed   bool
	hostAuthed   bool
	closed       bool
}

func (h *Hub) registerPeer(sessionID string, conn *relayConn) (*sessionPair, bool, error) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.closed {
		return nil, false, errors.New("relay hub shutting down")
	}
	pair, exists := h.sessions[sessionID]
	if !exists {
		pair = &sessionPair{
			readyCh:      make(chan struct{}),
			bothAuthedCh: make(chan struct{}),
			closedCh:     make(chan struct{}),
		}
		h.sessions[sessionID] = pair
	}
	if pair.closed {
		return nil, false, errors.New("relay session already closed")
	}
	wasWaiting := pair.controller != nil || pair.host != nil
	switch conn.role {
	case domain.RoleController:
		if pair.controller != nil {
			return nil, false, errors.New("controller slot already occupied")
		}
		pair.controller = conn
	case domain.RoleHost:
		if pair.host != nil {
			return nil, false, errors.New("host slot already occupied")
		}
		pair.host = conn
	default:
		return nil, false, errors.New("invalid relay role")
	}

	pairedNow := pair.controller != nil && pair.host != nil
	if pairedNow {
		if wasWaiting {
			h.waitingPeers.Add(-1)
		}
		h.activeRelays.Add(1)
		closeIfOpen(pair.readyCh)
	} else {
		h.waitingPeers.Add(1)
	}
	return pair, pairedNow, nil
}

// claimPairTimeout atomically closes an unpaired session on timeout.
// Returns false if the partner actually arrived before the lock was acquired.
func (h *Hub) claimPairTimeout(sessionID string, pair *sessionPair) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	if pair.closed {
		return false
	}
	if pair.controller != nil && pair.host != nil {
		return false
	}
	pair.closed = true
	if pair.controller != nil || pair.host != nil {
		h.waitingPeers.Add(-1)
	}
	if cur, ok := h.sessions[sessionID]; ok && cur == pair {
		delete(h.sessions, sessionID)
	}
	closeIfOpen(pair.readyCh)
	closeIfOpen(pair.bothAuthedCh)
	closeIfOpen(pair.closedCh)
	return true
}

func (h *Hub) awaitBothAuthed(pair *sessionPair, role domain.RelayRole) bool {
	h.mu.Lock()
	if pair.closed {
		h.mu.Unlock()
		return false
	}
	if role == domain.RoleController {
		pair.ctrlAuthed = true
	} else {
		pair.hostAuthed = true
	}
	if pair.ctrlAuthed && pair.hostAuthed {
		closeIfOpen(pair.bothAuthedCh)
		h.mu.Unlock()
		return true
	}
	h.mu.Unlock()

	timer := time.NewTimer(h.pairWaitTimeout)
	defer timer.Stop()
	select {
	case <-pair.bothAuthedCh:
		return !h.isPairClosed(pair)
	case <-pair.closedCh:
		return false
	case <-h.stopCh:
		return false
	case <-timer.C:
		return false
	}
}

func (h *Hub) getPeer(pair *sessionPair, selfRole domain.RelayRole) *relayConn {
	h.mu.Lock()
	defer h.mu.Unlock()
	if pair.closed {
		return nil
	}
	if selfRole == domain.RoleController {
		return pair.host
	}
	return pair.controller
}

func (h *Hub) cleanupSession(sessionID string, pair *sessionPair) {
	h.mu.Lock()
	if !pair.closed {
		pair.closed = true
		if pair.controller != nil && pair.host != nil {
			h.activeRelays.Add(-1)
		} else if pair.controller != nil || pair.host != nil {
			h.waitingPeers.Add(-1)
		}
		if cur, ok := h.sessions[sessionID]; ok && cur == pair {
			delete(h.sessions, sessionID)
		}
		closeIfOpen(pair.readyCh)
		closeIfOpen(pair.bothAuthedCh)
		closeIfOpen(pair.closedCh)
	}
	ctrl := pair.controller
	host := pair.host
	h.mu.Unlock()

	if ctrl != nil {
		_ = ctrl.ws.Close()
	}
	if host != nil {
		_ = host.ws.Close()
	}
}

func closeIfOpen(ch chan struct{}) {
	select {
	case <-ch:
	default:
		close(ch)
	}
}

func (h *Hub) isPairClosed(pair *sessionPair) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	return pair.closed
}
