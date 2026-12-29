package relayws

import (
	"bytes"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/gorilla/websocket"
	"github.com/luoqingciya/NovaDesk/server/internal/domain"
)

func TestReadRelayFrameFastPathAndSpillTiers(t *testing.T) {
	basePtr := borrowBaseFrameBuf()
	defer releaseBaseFrameBuf(basePtr)
	base := *basePtr

	for _, size := range []int{0, 128, 64 * 1024, 64*1024 + 1, 256*1024 + 7, 1024*1024 + 13} {
		payload := bytes.Repeat([]byte{byte(size%251 + 1)}, size)
		frame, spilled, tier, err := readRelayFrame(bytes.NewReader(payload), base)
		if err != nil {
			t.Fatalf("size=%d unexpected err: %v", size, err)
		}
		if !bytes.Equal(frame, payload) {
			t.Fatalf("size=%d payload mismatch (got len %d)", size, len(frame))
		}
		if size <= baseFrameBufSize && spilled != nil {
			t.Fatalf("size=%d should not spill", size)
		}
		if size > baseFrameBufSize && spilled == nil {
			t.Fatalf("size=%d should spill into tiered pool", size)
		}
		releaseSpillBuf(tier, spilled)
	}
}

func TestRelayCloseAllClosesPreAuthAndRejectsNewUpgrades(t *testing.T) {
	pub, _ := testRelayKeypair()
	hub := NewHub(pub, 5*time.Second, 10*1024*1024, nil)
	srv := httptest.NewServer(hub)
	defer srv.Close()
	wsURL := "ws" + strings.TrimPrefix(srv.URL, "http")

	// Open a pre-auth WebSocket without sending RelayAuthRequest.
	ws, _, err := websocket.DefaultDialer.Dial(wsURL, nil)
	if err != nil {
		t.Fatalf("dial pre-auth: %v", err)
	}
	defer ws.Close()

	// Wait briefly until ServeHTTP registers the pre-auth socket.
	time.Sleep(20 * time.Millisecond)
	hub.CloseAll()

	_ = ws.SetReadDeadline(time.Now().Add(time.Second))
	if _, _, readErr := ws.ReadMessage(); readErr == nil {
		t.Fatal("expected pre-auth websocket to be closed by CloseAll")
	}

	// Post-shutdown upgrades must be rejected with HTTP 503.
	rec := httptest.NewRecorder()
	req := httptest.NewRequest(http.MethodGet, "/ws/relay/v1", nil)
	hub.ServeHTTP(rec, req)
	if rec.Code != http.StatusServiceUnavailable {
		t.Fatalf("expected 503 after CloseAll, got %d", rec.Code)
	}
}

func BenchmarkReadRelayFrame64KB(b *testing.B) {
	basePtr := borrowBaseFrameBuf()
	defer releaseBaseFrameBuf(basePtr)
	base := *basePtr
	payload := make([]byte, 32*1024)
	var r bytes.Reader

	b.ReportAllocs()
	b.SetBytes(int64(len(payload)))
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		r.Reset(payload)
		frame, spilled, tier, err := readRelayFrame(&r, base)
		if err != nil || len(frame) != len(payload) {
			b.Fatal(err)
		}
		releaseSpillBuf(tier, spilled)
	}
}

func BenchmarkRelayForward64KB(b *testing.B) {
	pub, priv := testRelayKeypair()
	hub := NewHub(pub, 2*time.Second, 1024*1024*1024, nil)
	srv := httptest.NewServer(hub)
	defer srv.Close()
	defer hub.CloseAll()
	wsURL := "ws" + strings.TrimPrefix(srv.URL, "http")

	exp := time.Now().Add(time.Minute).UnixMilli()
	ctrlV, _ := domain.SignRelayVoucher(priv, domain.VoucherClaims{
		TokenID: "bench-c", SessionID: "bench-sess", DeviceID: "ctrl-b", Role: domain.RoleController, ExpiresAtMs: exp,
	})
	hostV, _ := domain.SignRelayVoucher(priv, domain.VoucherClaims{
		TokenID: "bench-h", SessionID: "bench-sess", DeviceID: "host-b", Role: domain.RoleHost, ExpiresAtMs: exp,
	})
	ch := make(chan *websocket.Conn, 1)
	go func() {
		ws, resp := authRelay(&testing.T{}, wsURL, "bench-sess", "ctrl-b", "controller", ctrlV)
		if !resp.Accepted {
			panic("ctrl auth failed")
		}
		ch <- ws
	}()
	hostWS, resp := authRelay(&testing.T{}, wsURL, "bench-sess", "host-b", "host", hostV)
	if !resp.Accepted {
		b.Fatal("host auth failed")
	}
	ctrlWS := <-ch
	defer hostWS.Close()
	defer ctrlWS.Close()

	payload := bytes.Repeat([]byte{0x5a}, 32*1024)
	doneRead := make(chan struct{})
	go func() {
		defer close(doneRead)
		for i := 0; i < b.N; i++ {
			if _, _, err := ctrlWS.ReadMessage(); err != nil {
				return
			}
		}
	}()

	b.ReportAllocs()
	b.SetBytes(int64(len(payload)))
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		if err := hostWS.WriteMessage(websocket.BinaryMessage, payload); err != nil {
			b.Fatal(err)
		}
	}
	<-doneRead
}
