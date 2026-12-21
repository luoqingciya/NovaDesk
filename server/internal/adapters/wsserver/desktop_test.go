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
	if got := caller.desktop.begin(&pb.DesktopQuery{SessionId: "sess-busy", ProbeId: "p1"}); got != "host" {
		t.Fatalf("expected caller ticket for host, got %q", got)
	}
	if got := callee.desktop.begin(&pb.DesktopQuery{SessionId: "sess-busy", ProbeId: "p2"}); got != "" {
		t.Fatalf("callee must not receive ticket, got %q", got)
	}
}

func TestDesktopTicket(t *testing.T) {
	var ticket desktopTicket
	q := &pb.DesktopQuery{SessionId: "s", ProbeId: "p"}
	if ticket.begin(q) != "" {
		t.Fatal("no prior call")
	}
	ticket.allow("s", "peer")
	if ticket.begin(q) != "peer" || ticket.begin(q) != "" {
		t.Fatal("rate limit")
	}
	if ticket.consume("s", "p", "other") || ticket.consume("old", "p", "peer") || ticket.consume("s", "wrong", "peer") {
		t.Fatal("wrong binding")
	}
	if !ticket.consume("s", "p", "peer") || ticket.consume("s", "p", "peer") {
		t.Fatal("reply replay")
	}
	ticket.allow("s", "peer")
	ticket.until = time.Now().Add(-time.Second)
	if ticket.begin(q) != "" {
		t.Fatal("expired")
	}
}
