package wsserver

import (
	pb "github.com/luoqingciya/NovaDesk/server/internal/protocol/v1"
	"testing"
	"time"
)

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
