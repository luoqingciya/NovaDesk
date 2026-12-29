package wsserver

import (
	"context"
	"sync"
	"time"

	"github.com/luoqingciya/NovaDesk/server/internal/domain"
	pb "github.com/luoqingciya/NovaDesk/server/internal/protocol/v1"
)

// One short-lived ticket per controller socket. A caller cannot use the
// status channel to look up arbitrary IDs or trigger a call on the host.
type desktopTicket struct {
	mu                   sync.Mutex
	session, peer, probe string
	until, next          time.Time
}

func (t *desktopTicket) allow(session, peer string) {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.session, t.peer, t.probe = session, peer, ""
	t.until = time.Now().Add(6 * time.Minute)
	t.next = time.Time{}
}

func (t *desktopTicket) begin(q *pb.DesktopQuery) (string, string) {
	t.mu.Lock()
	defer t.mu.Unlock()
	now := time.Now()
	if t.session != q.SessionId || !now.Before(t.until) {
		return "", "expired"
	}
	if now.Before(t.next) {
		return "", "waiting"
	}
	t.probe = q.ProbeId
	t.next = now.Add(2 * time.Second)
	return t.peer, ""
}

func (t *desktopTicket) consume(session, probe, peer string) bool {
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.session != session || t.peer != peer || t.probe != probe || probe == "" || !time.Now().Before(t.until) {
		return false
	}
	t.probe = ""
	return true
}

func (h *Hub) desktopQuery(ctx context.Context, c *clientConn, id string, q *pb.DesktopQuery) {
	if id == "" || c.evicted.Load() || h.connection(id) != c {
		return
	}
	peer, errState := c.desktop.begin(q)
	answer := func(state string, key []byte) {
		_ = c.sendEnvelope(h.newEnvelope(&pb.Envelope_DesktopReply{DesktopReply: &pb.DesktopReply{
			SessionId: q.SessionId, ProbeId: q.ProbeId, State: state, PeerPublicKey: key,
		}}))
	}
	if peer == "" {
		answer(errState, nil)
		return
	}
	caller, ok, err := h.svc.GetLease(ctx, id)
	if err != nil || !ok || !caller.IsActive(h.svc.Now()) {
		answer("expired", nil)
		return
	}
	target := h.connection(peer)
	lease, ok, err := h.svc.GetLease(ctx, peer)
	if target == nil || err != nil || !ok || !lease.IsActive(h.svc.Now()) {
		c.desktop.consume(q.SessionId, q.ProbeId, peer)
		answer("offline", nil)
		return
	}
	if target.presence {
		c.desktop.consume(q.SessionId, q.ProbeId, peer)
		answer("waiting", lease.PublicKey)
		return
	}
	query := &pb.DesktopQuery{SessionId: q.SessionId, ProbeId: q.ProbeId, CallerDeviceId: id, PeerPublicKey: caller.PublicKey}
	if target.sendEnvelope(h.newEnvelope(&pb.Envelope_DesktopQuery{DesktopQuery: query})) != nil {
		c.desktop.consume(q.SessionId, q.ProbeId, peer)
		answer("offline", nil)
	}
}

func (h *Hub) desktopReply(ctx context.Context, c *clientConn, id string, r *pb.DesktopReply) {
	if id == "" || c.evicted.Load() || h.connection(id) != c {
		return
	}
	switch r.State {
	case "ready", "locked", "manual", "busy":
	default:
		return
	}
	controller := h.connection(r.CallerDeviceId)
	if controller == nil || !controller.desktop.consume(r.SessionId, r.ProbeId, id) {
		return
	}
	lease, ok, err := h.svc.GetLease(ctx, id)
	if !ok || err != nil || !lease.IsActive(h.svc.Now()) {
		return
	}
	_ = controller.sendEnvelope(h.newEnvelope(&pb.Envelope_DesktopReply{DesktopReply: &pb.DesktopReply{
		SessionId: r.SessionId, ProbeId: r.ProbeId, State: r.State, PeerPublicKey: lease.PublicKey,
	}}))
}

func (h *Hub) allowDesktopWait(rec domain.SessionRecord) {
	if caller := h.connection(rec.CallerID); caller != nil {
		caller.desktop.allow(rec.SessionID, rec.CalleeID)
	}
}
