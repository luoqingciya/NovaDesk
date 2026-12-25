package wsserver

import (
	"github.com/luoqingciya/NovaDesk/server/internal/domain"
	pb "github.com/luoqingciya/NovaDesk/server/internal/protocol/v1"
	"testing"
	"time"
)

func TestAllowDesktopWaitOnRecord(t *testing.T) {
	hub := &Hub{conns: make(map[string]*clientConn)}
	caller := &clientConn{}
	callee := &clientConn{}
	hub.conns["ctrl"] = caller
	hub.conns["host"] = callee

	hub.allowDesktopWait(domain.SessionRecord{
		SessionID: "sess-busy",
		CallerID:  "ctrl",
		CalleeID:  "host",
	})
	if got, state := caller.desktop.begin(&pb.DesktopQuery{SessionId: "sess-busy", ProbeId: "p1"}); got != "host" || state != "" {
		t.Fatalf("expected caller ticket for host, got (%q, %q)", got, state)
	}
	if got, state := callee.desktop.begin(&pb.DesktopQuery{SessionId: "sess-busy", ProbeId: "p2"}); got != "" || state != "expired" {
		t.Fatalf("callee must not receive ticket, got (%q, %q)", got, state)
	}
}

func TestDesktopTicket(t *testing.T) {
	var ticket desktopTicket
	q := &pb.DesktopQuery{SessionId: "s", ProbeId: "p"}
	if peer, state := ticket.begin(q); peer != "" || state != "expired" {
		t.Fatal("no prior call")
	}
	ticket.allow("s", "peer")
	if peer, _ := ticket.begin(q); peer != "peer" {
		t.Fatal("first probe should succeed")
	}
	if peer, state := ticket.begin(q); peer != "" || state != "waiting" {
		t.Fatalf("throttled probe should return waiting, got (%q, %q)", peer, state)
	}
	if ticket.consume("s", "p", "other") || ticket.consume("old", "p", "peer") || ticket.consume("s", "wrong", "peer") {
		t.Fatal("wrong binding")
	}
	if !ticket.consume("s", "p", "peer") || ticket.consume("s", "p", "peer") {
		t.Fatal("reply replay")
	}
	ticket.allow("s", "peer")
	ticket.until = time.Now().Add(-time.Second)
	if peer, state := ticket.begin(q); peer != "" || state != "expired" {
		t.Fatalf("expired ticket should return expired, got (%q, %q)", peer, state)
	}
}
